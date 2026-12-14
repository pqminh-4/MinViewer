/// Mã quét phím vật lý chuẩn Windows (Set 1) kèm cờ Extended (`0xE0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WinScancode {
    pub scancode: u16,
    pub extended: bool,
}

/// Chuyển đổi mã phần cứng Windows raw (`NativeKeyCode::Windows(u16)`) sang `(scancode, extended)`.
/// Trên Windows / winit 0.30, các phím mở rộng mang tiền tố `0xE0xx` (lưu ý `0xE11D` là Pause, không phải ControlRight).
pub fn from_windows_raw_scancode(raw: u16) -> Option<WinScancode> {
    if raw == 0 {
        return None;
    }
    let prefix = raw >> 8;
    let code = raw & 0xFF;
    if code == 0 {
        return None;
    }
    if prefix == 0xE1 {
        return Some(WinScancode {
            scancode: 0x45,
            extended: false,
        });
    }
    let extended = prefix == 0xE0;
    Some(WinScancode {
        scancode: code,
        extended,
    })
}

/// Ánh xạ tên chuẩn `KeyCode` (W3C / winit `KeyCode` Debug name) sang Windows Hardware ScanCode Set 1.
pub fn map_keycode_name_to_win_scancode(name: &str) -> Option<WinScancode> {
    let (scancode, extended) = match name {
        "Escape" => (0x01, false),
        "Digit1" => (0x02, false),
        "Digit2" => (0x03, false),
        "Digit3" => (0x04, false),
        "Digit4" => (0x05, false),
        "Digit5" => (0x06, false),
        "Digit6" => (0x07, false),
        "Digit7" => (0x08, false),
        "Digit8" => (0x09, false),
        "Digit9" => (0x0a, false),
        "Digit0" => (0x0b, false),
        "Minus" => (0x0c, false),
        "Equal" => (0x0d, false),
        "Backspace" => (0x0e, false),
        "Tab" => (0x0f, false),

        "KeyQ" => (0x10, false),
        "KeyW" => (0x11, false),
        "KeyE" => (0x12, false),
        "KeyR" => (0x13, false),
        "KeyT" => (0x14, false),
        "KeyY" => (0x15, false),
        "KeyU" => (0x16, false),
        "KeyI" => (0x17, false),
        "KeyO" => (0x18, false),
        "KeyP" => (0x19, false),
        "BracketLeft" => (0x1a, false),
        "BracketRight" => (0x1b, false),
        "Enter" => (0x1c, false),
        "ControlLeft" => (0x1d, false),

        "KeyA" => (0x1e, false),
        "KeyS" => (0x1f, false),
        "KeyD" => (0x20, false),
        "KeyF" => (0x21, false),
        "KeyG" => (0x22, false),
        "KeyH" => (0x23, false),
        "KeyJ" => (0x24, false),
        "KeyK" => (0x25, false),
        "KeyL" => (0x26, false),
        "Semicolon" => (0x27, false),
        "Quote" => (0x28, false),
        "Backquote" => (0x29, false),
        "ShiftLeft" => (0x2a, false),
        "Backslash" => (0x2b, false),
        "IntlBackslash" => (0x56, false),

        "KeyZ" => (0x2c, false),
        "KeyX" => (0x2d, false),
        "KeyC" => (0x2e, false),
        "KeyV" => (0x2f, false),
        "KeyB" => (0x30, false),
        "KeyN" => (0x31, false),
        "KeyM" => (0x32, false),
        "Comma" => (0x33, false),
        "Period" => (0x34, false),
        "Slash" => (0x35, false),
        "ShiftRight" => (0x36, false),
        "NumpadMultiply" => (0x37, false),
        "AltLeft" => (0x38, false),
        "Space" => (0x39, false),
        "CapsLock" => (0x3a, false),

        "F1" => (0x3b, false),
        "F2" => (0x3c, false),
        "F3" => (0x3d, false),
        "F4" => (0x3e, false),
        "F5" => (0x3f, false),
        "F6" => (0x40, false),
        "F7" => (0x41, false),
        "F8" => (0x42, false),
        "F9" => (0x43, false),
        "F10" => (0x44, false),
        "Pause" => (0x45, false),
        "ScrollLock" => (0x46, false),

        "Numpad7" => (0x47, false),
        "Numpad8" => (0x48, false),
        "Numpad9" => (0x49, false),
        "NumpadSubtract" => (0x4a, false),
        "Numpad4" => (0x4b, false),
        "Numpad5" => (0x4c, false),
        "Numpad6" => (0x4d, false),
        "NumpadAdd" => (0x4e, false),
        "Numpad1" => (0x4f, false),
        "Numpad2" => (0x50, false),
        "Numpad3" => (0x51, false),
        "Numpad0" => (0x52, false),
        "NumpadDecimal" => (0x53, false),
        "NumpadEqual" => (0x59, false),

        "F11" => (0x57, false),
        "F12" => (0x58, false),
        "F13" => (0x64, false),
        "F14" => (0x65, false),
        "F15" => (0x66, false),
        "F16" => (0x67, false),
        "F17" => (0x68, false),
        "F18" => (0x69, false),
        "F19" => (0x6a, false),
        "F20" => (0x6b, false),
        "F21" => (0x6c, false),
        "F22" => (0x6d, false),
        "F23" => (0x6e, false),
        "F24" => (0x76, false),
        "NumpadComma" => (0x7e, false),

        // Phím mở rộng (Extended 0xE0)
        "NumpadEnter" => (0x1c, true),
        "ControlRight" => (0x1d, true),
        "NumpadDivide" => (0x35, true),
        "PrintScreen" => (0x37, true),
        "AltRight" => (0x38, true),
        "NumLock" => (0x45, true),
        "Home" => (0x47, true),
        "ArrowUp" => (0x48, true),
        "PageUp" => (0x49, true),
        "ArrowLeft" => (0x4b, true),
        "ArrowRight" => (0x4d, true),
        "End" => (0x4f, true),
        "ArrowDown" => (0x50, true),
        "PageDown" => (0x51, true),
        "Insert" => (0x52, true),
        "Delete" => (0x53, true),
        "SuperLeft" | "MetaLeft" => (0x5b, true),
        "SuperRight" | "MetaRight" => (0x5c, true),
        "ContextMenu" => (0x5d, true),
        // Phím Media / Âm lượng
        "AudioVolumeMute" => (0x20, true),
        "AudioVolumeDown" => (0x2e, true),
        "AudioVolumeUp" => (0x30, true),
        "MediaTrackNext" => (0x19, true),
        "MediaTrackPrevious" => (0x10, true),
        "MediaStop" => (0x24, true),
        "MediaPlayPause" => (0x22, true),
        _ => return None,
    };
    Some(WinScancode { scancode, extended })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_standard_and_extended_scancodes_accurately() {
        assert_eq!(
            map_keycode_name_to_win_scancode("KeyA"),
            Some(WinScancode {
                scancode: 0x1e,
                extended: false
            })
        );
        assert_eq!(
            map_keycode_name_to_win_scancode("ArrowUp"),
            Some(WinScancode {
                scancode: 0x48,
                extended: true
            })
        );
        assert_eq!(
            map_keycode_name_to_win_scancode("SuperLeft"),
            Some(WinScancode {
                scancode: 0x5b,
                extended: true
            })
        );
        assert_eq!(
            from_windows_raw_scancode(0xE048),
            Some(WinScancode {
                scancode: 0x48,
                extended: true
            })
        );
        assert_eq!(
            from_windows_raw_scancode(0x001C),
            Some(WinScancode {
                scancode: 0x1C,
                extended: false
            })
        );
    }
}
