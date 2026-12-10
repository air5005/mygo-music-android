# MyGo Music Rust

面向 Windows x64 和 Android 的原生音乐播放器。界面、音频播放、资料库和插件宿主由 Rust 实现。第三方 MyGo 音源仍使用其原有 JavaScript 文件，由 Rust 的 Boa 引擎运行。应用可独立启动，构建和运行都不需要 Go、Node.js 或自定义 Java/Kotlin 应用代码。

## 使用

- **Windows**。运行 `dist/MyGoMusic.exe`。可导入文件或目录，也可将音乐文件拖入窗口。若系统提示缺少 `VCRUNTIME140.dll`，安装 x64 运行库。[Microsoft Visual C++ 运行库](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist#latest-supported-redistributable-version)
- **Android 8.0 或更新版本**。安装 `dist/mygo-music-rust.apk`。打开 **本地歌曲 → 扫描设备音乐**，授予音乐访问权限后再次扫描。扫描结果来自 Android 系统媒体库。APK 声明了手机及 Android TV 启动入口。
- **在线音乐**。选择音源后搜索歌曲、专辑、艺人、歌单或播客。Windows 和 Android 会在设备获批后后台下载并检查九个默认插件。下载失败时可点击 **安装默认音源** 重试。普通在线曲目先缓存在本机，单文件上限 128 MiB。直接提供 MP3、AAC 或 Ogg 流的电台可边接收边播放。
- **多音源联搜**。输入一次关键词，同时查询已启用且支持搜索和播放的音源。结果按音源逐组出现，点击条目会交给该音源播放。**音源库 → MusicDL 清单**收录 57 个客户端及其接入状态。Apple 播客、维基共享资源的公版音频及 Audius 的公开曲目使用内置 Rust 音源。
- **本地资料库**。支持搜索、喜欢、最近播放、歌单、专辑、艺术家、队列、随机、循环、进度恢复、封面和 LRC 歌词。应用只有在用户主动继续播放时才恢复会话进度。

Windows 数据位于 `%LOCALAPPDATA%\MyGo Music Rust`。原 Go 版的 `local` 和 `session.json` 可以复制到此处，在第一次保存 Rust 资料库前尝试读入。原歌曲路径需要在当前系统上可访问。Android 数据保存在新应用的专用目录。插件目录为应用数据下的 `plugins`，本地安装时每个插件放在一个包含 `plugin.json` 的目录中。

**社区音源**从 **在线音乐 → 音源库** 搜索并按需安装，按音乐、电台与播客、私有曲库分类。安装器核对 GitHub 固定版本和 SHA-256。需要额外配置的音源在目录中注明使用条件，安装后可从 **音源管理 → 音源设置** 填写连接信息。需要其他客户端的条目提供上游入口。

**音源账户**。选中酷狗概念版、QQ 音乐、网易云、咪咕音乐或哔哩哔哩后，点击音源名称下方的 **扫码登录** 获取二维码并在手机上确认。可从 **音源管理 → 音源账户** 查看或退出当前账号。账户会话由 Windows DPAPI 或 Android Keystore 加密保存在本机。

**Jamendo**。已获批准的设备可在 **在线音乐 → 切换音源 → Jamendo** 直接搜索歌曲和公开歌单。歌单中的 **播放全部** 可按顺序连续播放，曲目也可通过多音源联搜找到。服务器集中保管 Jamendo Client ID。已有的个人 Client ID 仍可在 **音源管理 → 音源设置** 中使用。 [Jamendo 开发者平台](https://devportal.jamendo.com/)

## 应用内更新

点击标题栏版本号进入更新页。默认的**授权更新**使用与局域网传包相同的授权平台，支持邮箱或手机号验证码登录、团队选择和退出。Windows 用当前用户的 DPAPI 保存会话，Android 用 Android Keystore 加密保存。播放器的本地功能可在离线时使用。

在平台登记 App `mygo-music-rust`，为团队开通许可并为登录账号分配席位。Windows 使用 `windows` 平台，Android 使用 `android` 平台，渠道均为 `private`。登记的 `build` 和 `version` 应与安装包一致。每次下载前，客户端在 HTTPS 平台重新检查团队和版本，使用新签发的短时链接。下载校验文件长度，并在服务端提供 SHA-256 时比对摘要。安装前再次检查本地文件完整性，Android 还会核对授权构建号。可在构建前用 `MYGO_LICENSE_ORIGIN` 指定部署的 HTTPS 入口。[默认授权平台](https://license.yaochuhong.ccwu.cc/healthz)

切换到**公开更新**后，**立即检查**查找 GitHub 新版，**版本历史**列出此更新渠道的 Rust 版本和预发行标记。选择**下载更新**后可查看进度并取消。公开包按 GitHub Release 附件登记的大小和 SHA-256 校验文件。

- Windows 选择**安装并重启**。更新程序等待当前播放器正常退出，替换 EXE 后重启。新版启动失败时恢复原 EXE。安装位置需要当前用户具备写权限。
- Android 选择**继续安装**。应用核对包名、版本及签名证书后打开系统安装确认。首次侧载升级可能需要开启该应用的安装权限，授权后回到更新页再选一次继续安装。新 APK 要沿用原包名 `io.github.air5005.mygomusic.rust` 和原安装包的签名证书，并递增 `versionCode`。

默认更新渠道为 [air5005/mygo-music-android 的 Releases](https://github.com/air5005/mygo-music-android/releases)，仅识别下面的 Rust 专用附件。发行到其他公开仓库时，可在构建前设置 `MYGO_UPDATE_REPOSITORY=owner/repository`。稳定更新只选择高于当前版本的正式版，预发行版显示在历史中。

| GitHub Release 示例 | 附件 |
| --- | --- |
| 标记 `v0.1.2` | `mygo-music-rust-0.1.2-windows-x64.exe` |
| 标记 `v0.1.2` | `mygo-music-rust-0.1.2-android.apk` |

`scripts/Build-UpdateRelease.ps1` 会在 `dist/releases/v<版本号>/` 输出可上传的同名附件，同时更新 `dist/` 下的便捷文件名。发布时，GitHub 的 Release 附件元数据须包含 SHA-256 摘要。

```powershell
.\scripts\Build-UpdateRelease.ps1 -NdkDirectory $env:ANDROID_NDK_HOME
```

`0.1.2` 使用构建号 `3`，默认读取 `build-number.txt`。后续发布时递增该文件里的值，或通过 `-VersionCode` 同时传给两端。可用 `-BaselineApk` 指定上一版 APK，让脚本检查新旧版本的包名、签名和版本码。

## 构建

Windows 需要 Rust MSVC 工具链、Visual Studio C++ Build Tools 和 Windows SDK。

```powershell
rustup target add x86_64-pc-windows-msvc
cargo build --locked --release --target x86_64-pc-windows-msvc --bin MyGoMusic
```

产物为 `target/x86_64-pc-windows-msvc/release/MyGoMusic.exe`。

在 Windows 上构建 Android APK 还需要 JDK 17、Android SDK Platform 36、Build Tools 35.0.0 和 NDK r28 或更新版本。使用脚本的默认调试密钥可生成用于侧载的 APK。自有密钥参数见脚本开头。

```powershell
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
.\scripts\Build-Android.ps1 -SdkDirectory $env:ANDROID_HOME -NdkDirectory $env:ANDROID_NDK_HOME
```

通用 APK 含 `arm64-v8a`、`armeabi-v7a` 和 `x86_64`。可通过 `-Abi` 只构建所需架构。

## 迁移基线与范围

基线为 [air5005/mygo-music-android 的 `74de493`](https://github.com/air5005/mygo-music-android/tree/74de49374c3b9f665973d83b60bec5576ef1c3c6)。原项目使用 AGPL-3.0，本重构沿用该许可。源代码检出保留在 `.reference/upstream`，可用于重放测试。

```powershell
cargo fmt --all --check
cargo test --locked
cargo test --locked replay_upstream_audio -- --ignored
```

资料库测试读取从原 Go 实现导出的文件名和歌词结果。音频回放使用原版的八个音频样本检查解码和定位，部分 AAC 帧数和容器时长存在差异。插件测试使用原版示例插件和[原始运行结果](tests/fixtures/provider-demo-go.json)验证脚本执行、搜索、歌词、喜欢和网络权限。九个默认插件的归档验证需将 `MYGO_TEST_PINNED_STARTERS` 指向归档目录，然后运行 `cargo test --locked loads_all_original_pinned_starters -- --ignored`。

这版已接入音源搜索、首页、专辑和歌单等目录、播客节目、电台、播放和设置。原版完整的账户登录、在线收藏和评论操作、HLS、播客转写、后台媒体会话、桌面托盘和歌词舞台动效仍待迁移。Android 手机和电视上的音乐权限、遥控器和软键盘需要目标设备验收。

2026-12-08 在 Windows 上，九个固定版本归档均能完成 SHA-256 校验、安装和插件加载。实时目录查询中，网易云、Bilibili、酷狗概念版、咪咕、波点和 Incompetech 返回了结果。QQ 音乐该轮返回 HTTP 500，雀乐在 Go 与 Rust 上均出现网络错误，RoamDial 的大型目录在 Rust 调试版中处理超时。实时查询只验证目录响应。

## 许可证

[AGPL-3.0](LICENSE)
