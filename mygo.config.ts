// The configuration of the app, which `mygo dev` and `mygo build` evaluate with
// Bun, of the command running. The development app (`mygo dev`) opens links of a
// scheme of its own, for the installed app to keep mygo-music:// links.
const androidBuild = process.env.MYGO_MUSIC_ANDROID === "1";

export default ({ command }: { command: string }) => ({
  name: "MyGo Music",
  identifier: androidBuild ? "io.github.air5005.mygomusic" : "dev.egoist.music",
  slug: androidBuild ? "mygo-music-android" : "mygo-music",
  version: (androidBuild && process.env.MYGO_MUSIC_ANDROID_VERSION) || "0.1.26",
  out: "build",
  urlSchemes: [androidBuild ? "mygo-music-android" : command === "dev" ? "mygo-music-dev" : "mygo-music"],
  updates: androidBuild ? undefined : {
    publicKey: "WzJsOGNIuf6mcEqo5ff8jub+NoQQOEk4JXreLPYjgyQ=",
    github: "egoist/mygo-music",
  },
  macos: {
    icon: "icon/AppIcon.icon",
    minimumSystemVersion: "13.0",
    signingIdentity: "Developer ID Application: xinyu zeng (GJE9R5VE87)",
    notarize: { keychainProfile: "notary" },
  },
  linux: {
    comment: "A music player for your files and more",
    categories: ["AudioVideo", "Audio", "Player"],
    webview: false,
  },
  android: {
    minSdk: 26,
    tv: true,
  },
});
