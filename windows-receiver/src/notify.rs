use winrt_notification::{Duration, Sound, Toast};

pub fn show_toast(enabled: bool, title: &str, body: &str) {
    if !enabled {
        return;
    }
    let title = title.to_string();
    let body = body.to_string();
    std::thread::spawn(move || {
        // Use PowerShell / Explorer AppUserModelID so Windows 10/11 displays the toast reliably
        let _ = Toast::new(Toast::POWERSHELL_APP_ID)
            .title(&title)
            .text1(&body)
            .sound(Some(Sound::Default))
            .duration(Duration::Short)
            .show();
    });
}
