use syntra_core::phrase;
use syntra_core::phrase::pick;
use syntra_linux::LinuxError;

pub fn failure(error: &LinuxError, russian: bool) -> [String; 2] {
    let (reason, detail) = match error {
        LinuxError::Window(detail) => (phrase!("The desktop did not provide a window. Check that a Wayland or X11 session is running.", "Рабочий стол не предоставил окно. Проверьте, что запущен сеанс Wayland или X11."), detail.as_str()),
        LinuxError::Graphics(detail) => (phrase!("OpenGL ES did not start. Check the graphics driver and Mesa.", "Не удалось запустить OpenGL ES. Проверьте графический драйвер и Mesa."), detail.as_str()),
        LinuxError::DeviceLost => (phrase!("The connection to the graphics device was lost. Start Syntra again.", "Потеряна связь с графическим устройством. Запустите Syntra снова."), ""),
        LinuxError::NoFonts => (phrase!("No usable font was found. Install Fontconfig and a font such as DejaVu Sans.", "Не найден подходящий шрифт. Установите Fontconfig и шрифт, например DejaVu Sans."), ""),
        LinuxError::InvalidSize => (phrase!("The desktop reported an invalid window size or scale.", "Рабочий стол сообщил недопустимый размер или масштаб окна."), ""),
    };
    let title = pick(phrase!("Syntra could not open its window", "Не удалось открыть окно Syntra"), russian).into_owned();
    let mut body = pick(reason, russian).into_owned();
    if !detail.is_empty() {
        body.push('\n');
        body.push_str(detail);
    }
    [title, body]
}

#[cfg(test)]
mod tests;
