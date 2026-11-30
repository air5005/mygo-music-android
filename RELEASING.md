# 发布安卓 APK

1. 在 GitHub 仓库的 **Releases → Draft a new release** 创建 Release。
2. 创建新标签（如 `v0.1.27`），目标选择包含当前工作流的提交，例如最新的 `main`。已有标签会使用标签当前指向的提交。
3. 填写发布说明并点击 **Publish release**。正式发布和预发布都会触发 **Android APK** 工作流。
4. 构建成功后，对应版本的 `mygo-music-android-0.1.27.apk` 会出现在该 Release 的 **Assets**。构建记录和 SHA-256 校验文件可在 Actions 中查看。

标签支持 `v1.2.3` 或 `v1.2.3-rc.1`。发布时 APK 的版本名称和文件名都来自标签。推送 `main` 或手动运行 Actions 会生成测试产物。

现有打包使用调试签名。不同 GitHub 托管运行器生成的 APK 可能需要卸载旧包再安装。用于连续覆盖升级的发行包须配置固定的安卓签名密钥。

此流程在发布后上传附件，仓库需允许修改已发布 Release 的附件。使用工作流的默认 `GITHUB_TOKEN` 新建 Release 不会触发本工作流，通过 GitHub 网页或已登录用户的 `gh release create` 发布即可自动打包。
