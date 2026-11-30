# MyGo Music 安卓移植

这个项目以 [MyGo Music v0.1.26](https://github.com/egoist/mygo-music/tree/v0.1.26) 为起点，保留上游 Git 历史及 [AGPL-3.0 许可](LICENSE)。目标是用同一个 APK 支持安卓手机和运行 Android 的小米电视。

## 默认音源

安卓首版在首次联网启动时从插件作者仓库下载以下九个固定版本，并在校验 SHA-256 和插件标识后安装。安装成功后出现在来源选择器。失败的源会在下一次启动重试，已经安装过并移除的源不会自动装回来。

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

免登录播放取决于各平台当时开放的曲目、地区和网络。RoamDial 是网络电台。Bilibili 的普通 AAC 播放不依赖桌面外部解码程序。安卓首次安装使用插件的网络权限，外部程序权限保持未授权。

## 构建 APK

从仓库的 **Actions → Android APK** 查看构建，成功后可在运行页面下载 `mygo-music-android-apk`，解压得到 APK 和 SHA-256 校验文件。测试包由 Android 调试密钥签名，适合侧载验证。

发布 GitHub Release 后，CI 会按标签对应的提交构建，并把 APK 附到该 Release 的 **Assets**。版本和文件名取自标签。参见[发布说明](RELEASING.md)。

本地需要 Go 1.27.3、Bun、JDK 17、Android SDK 36 和 Android NDK `27.1.12297006`。设置 `ANDROID_HOME` 和 `JAVA_HOME`，然后在 Linux、macOS 或 Git Bash 运行：

```bash
bash scripts/build-android.sh
```

脚本基于 MyGo `v0.10.0` 和仓库内的电视补丁构建。输出在 `build/android/`。通用包包含 `arm64-v8a`、`armeabi-v7a` 和 `x86_64`，应用 ID 为 `io.github.air5005.mygomusic`。可传入 `android/arm64`、`android/arm` 或 `android/amd64` 单独构建某个 ABI。

## 设备验收

- 安卓手机验证触屏和系统键盘，使用普通安卓启动器打开 APK。
- 小米电视验证通过 U 盘安装、从电视桌面启动，并仅用遥控器方向键、确认键及返回键完成切源、输入、播放和暂停。
- 目标最低版本为 Android 8.0（API 26）。电视以设备实际系统版本和 ABI 为准，两者可用 `adb shell getprop ro.build.version.sdk` 和 `adb shell getprop ro.product.cpu.abilist` 查看。
- 逐源验证免登录搜索和播放，用实际播放进度区分完整版、试听片段和直播流。

参考 [Android TV 应用开发指南](https://developer.android.com/training/tv/get-started/create)和[小米电视 U 盘安装说明](https://www.mi.com/global/support/article/KA-06405/)。
