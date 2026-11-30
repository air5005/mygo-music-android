# MyGo Music 安卓移植

这个项目以 [MyGo Music v0.1.26](https://github.com/egoist/mygo-music/tree/v0.1.26) 为起点，保留上游 Git 历史及 [AGPL-3.0 许可](LICENSE)。目标是用同一个 APK 支持安卓手机和运行 Android 的小米电视。

## 默认音源

安卓首版的默认目录包括以下九个 MyGo 插件。目标是在联网后自动安装，让手机和电视能从来源选择器直接切换。

| 音源 | 上游插件 |
| --- | --- |
| 网易云音乐 | [hubandad/mygo-music-netease](https://github.com/hubandad/mygo-music-netease) |
| Bilibili | [GentleM4dman/mygo-music-bilibili](https://github.com/GentleM4dman/mygo-music-bilibili) |
| 酷狗概念版 | [bitbyte404/mygo-music-kugou-lite](https://github.com/bitbyte404/mygo-music-kugou-lite) |
| 咪咕音乐 | [Maker-World/MygoMusicMigu](https://github.com/Maker-World/MygoMusicMigu) |
| QQ 音乐 | [Lorpaves/mygo-music-qqmusic](https://github.com/Lorpaves/mygo-music-qqmusic) |
| 雀乐 | [popeyelau/mygo-queyue](https://github.com/popeyelau/mygo-queyue) |
| 波点音乐 | [amqsy/mygo-music-bodian](https://github.com/amqsy/mygo-music-bodian) |
| Incompetech | [Jimmyzzt/mygo-music-incompetech](https://github.com/Jimmyzzt/mygo-music-incompetech) |
| RoamDial | [GYRYEZ/mygo-music-roamdial](https://github.com/GYRYEZ/mygo-music-roamdial) |

免登录播放的验收以各平台可匿名试听的曲目为准。RoamDial 使用电台播放场景验收。

## 设备验收

- 安卓手机验证触屏和系统键盘，使用普通安卓启动器打开 APK。
- 小米电视验证通过 U 盘安装、从电视桌面启动，并仅用遥控器方向键、确认键及返回键完成切源、输入、播放和暂停。
- 目标最低版本为 Android 8.0（API 26）。电视以设备实际系统版本和 ABI 为准，两者可用 `adb shell getprop ro.build.version.sdk` 和 `adb shell getprop ro.product.cpu.abilist` 查看。
- 逐源验证免登录搜索和播放，用实际播放进度区分完整版、试听片段和直播流。

参考 [Android TV 应用开发指南](https://developer.android.com/training/tv/get-started/create)和[小米电视 U 盘安装说明](https://www.mi.com/global/support/article/KA-06405/)。
