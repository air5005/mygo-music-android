#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(not(target_os = "android"))]
fn main() -> eframe::Result {
    #[cfg(target_os = "windows")]
    match mygo_music_rust::handle_update_command() {
        Ok(true) => return Ok(()),
        Ok(false) => {}
        Err(error) => {
            let message = format!("{error:#}");
            rfd::MessageDialog::new()
                .set_title("MyGo Music 更新失败")
                .set_description(&message)
                .set_level(rfd::MessageLevel::Error)
                .show();
            return Err(eframe::Error::AppCreation(Box::new(std::io::Error::other(
                message,
            ))));
        }
    }
    mygo_music_rust::run()
}

#[cfg(target_os = "android")]
fn main() {}
