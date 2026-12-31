# 图片预览

[English](README.md)

在 Winc 中打开更多图片格式。双击文件即可在独立标签页中预览，标签标题显示原图尺寸。使用 Winc 的文档视图缩放、滚动查看图片，缩放时保留透明度。

## 安装

适用于 Winc 0.4.0 及以上版本，支持 macOS、Windows、Linux 的 arm64 和 x64 架构。在「设置 → 插件 → 添加插件」中选择 Git，输入 `https://github.com/kimbleex/winc-image-preview`。启用「图片预览」并批准启动插件程序。在文件树或标签页的「打开方式」菜单中可以切换查看器。

## 支持的文件

| 扩展名 | 预览内容 |
| --- | --- |
| .avif、.heic、.heif | 主静态图片，包括 AV1 和 HEVC 编码的照片 |
| .jxl | JPEG XL 首帧 |
| .psd | Photoshop 合成图，支持原始数据或 RLE 压缩的 8/16 位 RGB、RGBA 和灰度图 |
| .icns | 可解码的最大尺寸图标 |
| .qoi、.tga | Quite OK Image 和 Targa |
| .dds | DXT1、DXT3、DXT5 纹理的最高分辨率图层及对应的 DX10 格式 |
| .exr、.hdr | RGB OpenEXR 和 Radiance，压缩高光以适应 SDR 屏幕 |
| .pbm、.pgm、.ppm、.pam、.pnm | Netpbm 系列图片 |

插件提供只读文件预览。Markdown 内嵌图片由 Winc 内置渲染器处理。文件最大 256 MiB，单边最长 32,768 像素，单图最多 67,108,864 像素，每个进程最多缓存 134,217,728 个已解码像素。不透明图片使用 RGB 缓存，每像素 3 字节，带透明度的图片使用 RGBA 缓存，每像素 4 字节。像素预算支持 4800 万和 5000 万像素照片，也可同时打开两张。Winc 或具体解码器可能设有更低的上限。

## 权限与数据

插件仅申请启动自带程序的权限。Winc 为打开的文件提供本地临时快照，SSH 远端文件也通过快照读取。插件在本机解码，将像素缓存在内存中，通过插件协议或 Winc 提供的临时文件返回可见区域的 RGBA 图块。关闭标签页或 Winc 释放视图时，插件释放对应图片。原文件只读，插件无持久化存储，也不会向外部服务发送数据。

解码器已包含在程序中。安装时 Winc 从本仓库的 GitHub Release 下载对应平台的压缩包，并核对大小和 SHA-256。许可证见 LICENSE 和 THIRD_PARTY_NOTICES.txt。
