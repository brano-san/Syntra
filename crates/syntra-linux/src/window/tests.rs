use super::*;

#[test]
fn feedback13_contrast_suspends_both_effects_without_changing_user_preference() {
    let supported = Effects { alpha: true, blur: true };
    assert!(!supported.allowed(true).alpha && !supported.allowed(true).blur);
    assert!(supported.allowed(false).alpha && supported.allowed(false).blur);
    let alpha_only = Effects { alpha: true, blur: false };
    assert!(alpha_only.allowed(false).alpha && !alpha_only.allowed(false).blur);
}

library_api!(TestDisplay, "libX11.so.6", {
    open = c"XOpenDisplay": fn(*const c_char) -> *mut c_void;
    close = c"XCloseDisplay": fn(*mut c_void) -> c_int;
    own = c"XSetSelectionOwner": fn(*mut c_void, c_ulong, c_ulong, c_ulong) -> c_int;
});

#[test]
#[ignore = "requires Xvfb with -displayfd support"]
fn feedback13_kwin_requires_compositing_and_advertised_effect() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::ptr::NonNull;
    struct Server(Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut server = Server(Command::new("Xvfb").args(["-displayfd", "1", "-terminate", "-nolisten", "tcp", "-nolisten", "unix", "-screen", "0", "800x600x24"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?);
    let pipe = server.0.stdout.take().ok_or("no display number pipe")?;
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    let reader = std::thread::spawn(move || {
        let _ = send.send(BufReader::new(pipe).lines().next().transpose());
    });
    let number = receive.recv_timeout(std::time::Duration::from_secs(5))??.ok_or("Xvfb did not start")?;
    reader.join().map_err(|_| "Xvfb reader failed")?;
    let name = CString::new(format!(":{}", number.trim().parse::<u16>()?))?;
    let display = TestDisplay::load().ok_or("missing Xlib")?;
    let x = X11::load().ok_or("missing Xlib symbols")?;
    // SAFETY: We use a private Xvfb server and its screen 0, with display handles borrowed only before XCloseDisplay.
    unsafe {
        let d = NonNull::new((display.open)(name.as_ptr())).ok_or("cannot open virtual display")?;
        let raw = raw_window_handle::XlibDisplayHandle::new(Some(d), 0);
        let handle = DisplayHandle::borrow_raw(RawDisplayHandle::Xlib(raw));
        let root = (x.root)(d.as_ptr(), 0);
        let selection = (x.intern)(d.as_ptr(), c"_NET_WM_CM_S0".as_ptr(), 0);
        (x.intern)(d.as_ptr(), BLUR_REGION.as_ptr(), 0);
        assert!(!Effects::detect(handle).alpha);
        (display.own)(d.as_ptr(), selection, root, 0);
        assert!(Effects::detect(handle).alpha && !Effects::detect(handle).blur);
        set_x11_blur(handle, root, true);
        assert!(Effects::detect(handle).blur);
        (display.own)(d.as_ptr(), selection, 0, 0);
        assert!(!Effects::detect(handle).blur);
        set_x11_blur(handle, root, false);
        (display.own)(d.as_ptr(), selection, root, 0);
        assert!(!Effects::detect(handle).blur);
        (display.close)(d.as_ptr());
    }
    let deadline = Instant::now() + std::time::Duration::from_secs(2);
    while server.0.try_wait()?.is_none() && Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Ok(())
}

#[test]
fn desktop_entry_and_window_share_the_application_icon() -> Result<(), LinuxError> {
    let icon = window_icon()?;
    assert_eq!((icon.width(), icon.height()), (128, 128));
    assert!(icon.buffer().as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 0));
    let launcher = include_str!("../../../../assets/syntra.desktop");
    for key in ["Icon", "StartupWMClass"] {
        assert!(launcher.lines().any(|line| line == format!("{key}={APP_ID}")));
    }
    Ok(())
}
