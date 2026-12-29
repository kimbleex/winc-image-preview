mod decode;
mod raster;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use image::RgbaImage;
use serde_json::{Value, json};
use winc_plugin::{
    Call, Cancel, Fault, FileMount, Handler, Host, Location, Messages, ReleaseView, Reply, Revert,
    RpcError, TileRequest, Tiles, ViewCaps, ViewKey, number,
};

const PAGE: &str = "preview";
const NODE: &str = "image";
const MAX_CACHED_PIXELS: u64 = 128 * 1024 * 1024;

struct View {
    key: ViewKey,
    image: RgbaImage,
}

struct Tab {
    location: Location,
    view: Option<View>,
}

impl Tab {
    fn path(&self) -> &Path {
        match &self.location {
            Location::Local(path) => path,
            Location::Remote { path, .. } => Path::new(path),
        }
    }

    fn title(&self, tab: u64) -> Value {
        let name = self.path().file_name().and_then(|s| s.to_str());
        let title = match (name, &self.view) {
            (Some(name), Some(view)) => {
                format!("{name} · {} × {}", view.image.width(), view.image.height())
            }
            _ => String::new(),
        };
        json!({"page": PAGE, "tab": tab, "title": title})
    }
}

#[derive(Default)]
struct Viewer {
    caps: Option<ViewCaps>,
    tabs: HashMap<u64, Tab>,
    tiles: Tiles,
}

impl Viewer {
    fn event(&mut self, host: &Host, method: &str, p: &Value) -> Result<(), RpcError> {
        match method {
            "winc/initialize" => {
                self.caps = ViewCaps::negotiate(
                    &host.init(),
                    &["rgbaFile", "rgbaBase64"],
                    &[],
                    Some("tab"),
                );
            }
            "winc/releaseView" => {
                let release = ReleaseView::parse(p)?;
                for tab in self.tabs.values_mut() {
                    if tab.view.as_ref().is_some_and(|v| {
                        v.key.view == release.view && release.covers(v.key.snapshot)
                    }) {
                        tab.view = None;
                    }
                }
            }
            _ if p["page"] != PAGE => {}
            "winc/pageOpened" => {
                let tab = number(&p["tab"])?;
                let node = if let Some(caps) = &self.caps {
                    self.tabs.insert(
                        tab,
                        Tab {
                            location: Location::parse(p)?,
                            view: None,
                        },
                    );
                    json!({"type":"documentView", "id":NODE, "version":1, "formats":caps.formats})
                } else {
                    json!({"type":"text", "tone":"error", "text":host.tr("upgrade")})
                };
                host.notify(
                    "winc/render",
                    json!({"page":PAGE, "tab":tab, "nodes":[node]}),
                );
            }
            "winc/pageClosed" => {
                self.tabs.remove(&number(&p["tab"])?);
            }
            "winc/pageMoved" => {
                let tab = number(&p["tab"])?;
                if let Some(entry) = self.tabs.get_mut(&tab) {
                    entry.location = Location::parse(p)?;
                    host.notify("winc/setTitle", entry.title(tab));
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn layout(&mut self, call: &mut Call) -> Reply {
        let p = &call.params;
        let tab = number(&p["tab"])?;
        let entry = self.tabs.get(&tab).ok_or(Fault::Stale)?;
        let caps = self.caps.as_ref().ok_or(Fault::Invalid)?;
        if p["page"] != PAGE {
            return Err(Fault::Invalid.into());
        }
        let (key, content) = if call.method == "winc/revert" {
            let revert = Revert::parse(p)?;
            let current = entry.view.as_ref().ok_or(Fault::Stale)?;
            if current.key.view != revert.key.view
                || current.key == revert.key
                || revert
                    .location
                    .as_ref()
                    .is_some_and(|loc| *loc != entry.location)
            {
                return Err(Fault::Stale.into());
            }
            (revert.key, revert.content)
        } else {
            let mount = FileMount::parse(p)?;
            if mount.id != NODE || mount.source != entry.location {
                return Err(Fault::Stale.into());
            }
            (mount.key, mount.content)
        };
        let mut available = MAX_CACHED_PIXELS;
        for (&id, other) in &self.tabs {
            if id != tab
                && let Some(view) = &other.view
            {
                if view.key.view == key.view {
                    return Err(Fault::Stale.into());
                }
                available -= (view.image.len() / 4) as u64;
            }
        }

        let bytes = content.read(caps.limit("fileBytes", 256 << 20), &call.cancel)?;
        let limits = decode::Limits::new(available, caps.limit("pageSide", 32_768) as u32);
        let image = limits.read(entry.path(), &bytes, &call.cancel)?;
        let reply = json!({
            "pages": [{"width":image.width(), "height":image.height()}],
            "features": [], "readOnly": true
        });
        // Keep the previous snapshot available if the replacement failed or was cancelled.
        call.cancel.check()?;
        let entry = self.tabs.get_mut(&tab).ok_or(Fault::Stale)?;
        entry.view = Some(View { key, image });
        call.then_notify("winc/setTitle", entry.title(tab));
        Ok(reply)
    }

    fn tile(&self, p: &Value, cancel: &Cancel) -> Reply {
        let key = ViewKey::parse(p)?;
        let view = self
            .tabs
            .values()
            .filter_map(|tab| tab.view.as_ref())
            .find(|v| v.key == key)
            .ok_or(Fault::Stale)?;
        let request = TileRequest::parse(p, self.caps.as_ref().ok_or(Fault::Invalid)?)?;
        if request.index != 0 {
            return Err(Fault::Invalid.into());
        }
        let rgba = raster::tile(&view.image, request.size, request.rect, cancel)?;
        let protected: Vec<_> = self
            .tabs
            .values()
            .filter_map(|tab| tab.location.local())
            .collect();
        self.tiles.deliver(&request, &rgba, &protected, cancel)
    }
}

#[derive(Default)]
struct Plugin(Mutex<Viewer>);

impl Handler for Plugin {
    fn notify(&self, host: &Host, method: &str, params: Value) {
        let mut viewer = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = viewer.event(host, method, &params);
    }

    fn request(&self, _host: &Host, call: &mut Call) -> Reply {
        let mut viewer = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match call.method.as_str() {
            "winc/viewLayout" | "winc/revert" => viewer.layout(call),
            "winc/viewTile" => viewer.tile(&call.params, &call.cancel),
            "winc/viewEdit" | "winc/save" => Err(Fault::Readonly.into()),
            _ => Err(Fault::Method.into()),
        }
    }
}

fn main() {
    let messages = Messages::new(
        &[
            (
                "en-US",
                include_str!("../plugins/image-preview/locales/en-US.json"),
            ),
            (
                "zh-CN",
                include_str!("../plugins/image-preview/locales/zh-CN.json"),
            ),
        ],
        |fault| match fault {
            Fault::Invalid | Fault::Method => "invalid",
            Fault::Limit => "limit",
            Fault::Stale => "stale",
            Fault::Readonly => "readonly",
            Fault::Busy => "busy",
            Fault::Target => "target",
            Fault::Failed => "decode",
            Fault::Cancelled => "cancelled",
        },
    );
    winc_plugin::serve(messages, Plugin::default());
}
