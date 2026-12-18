//! Repair console input inherited from an interrupted hidden-password prompt.
#[cfg(windows)]
mod native {
    use windows::Win32::{Foundation::BOOL, System::Console::*};
    fn input_mode(mode: u32) -> u32 {
        (mode
            | ENABLE_PROCESSED_INPUT.0
            | ENABLE_LINE_INPUT.0
            | ENABLE_ECHO_INPUT.0
            | ENABLE_EXTENDED_FLAGS.0)
            & !ENABLE_QUICK_EDIT_MODE.0
    }
    fn restore() -> anyhow::Result<()> {
        let Ok(handle) = (unsafe { GetStdHandle(STD_INPUT_HANDLE) }) else {
            return Ok(());
        };
        let mut mode = CONSOLE_MODE(0);
        // Redirected stdin is intentionally left untouched.
        if unsafe { GetConsoleMode(handle, &mut mode) }.is_err() {
            return Ok(());
        }
        unsafe { SetConsoleMode(handle, CONSOLE_MODE(input_mode(mode.0))) }?;
        Ok(())
    }
    unsafe extern "system" fn interrupted(event: u32) -> BOOL {
        if event == CTRL_C_EVENT || event == CTRL_BREAK_EVENT {
            let _ = restore();
        }
        BOOL(0) // Preserve normal cancellation after restoring echo and line input.
    }
    pub fn prepare() -> anyhow::Result<()> {
        restore()?;
        static REGISTER: std::sync::Once = std::sync::Once::new();
        REGISTER.call_once(|| {
            let _ = unsafe { SetConsoleCtrlHandler(Some(interrupted), true) };
        });
        Ok(())
    }
}
pub fn prepare() -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        native::prepare()?;
    }
    Ok(())
}
