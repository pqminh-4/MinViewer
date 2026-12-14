/// Chuẩn hóa tên chất liệu nền cửa sổ (Windows 11 Acrylic / Mica Alt / Mica / Solid)
pub fn normalize_backdrop_material(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "acrylic" => "acrylic",
        "mica_alt" | "tabbed" => "mica_alt",
        "mica" => "mica",
        "solid" | "none" => "solid",
        _ => "mica",
    }
}

/// Ánh xạ chất liệu cửa sổ thực tế theo chế độ hiệu năng (`full` / `balanced` / `low_spec`)
pub fn resolve_effective_backdrop(performance_mode: &str, requested_material: &str) -> &'static str {
    let perf = crate::config::normalize_performance_mode(performance_mode);
    let mat = normalize_backdrop_material(requested_material);
    match perf {
        // Chế độ máy yếu: ép tắt hoàn toàn DWM backdrop để tiết kiệm GPU/compositor
        "low_spec" => "solid",
        // Chế độ cân bằng: tránh Acrylic thời gian thực nặng GPU, tự hạ về Mica nhẹ
        "balanced" => {
            if mat == "acrylic" {
                "mica"
            } else {
                mat
            }
        }
        _ => mat,
    }
}

/// Áp dụng hiệu ứng bo góc Windows 11 & đồng bộ Dark/Light/Backdrop trực tiếp lên `HWND` bản địa.
/// Với Slint thuần native (opaque surface sắc nét theo Concept 1 Spatial Obsidian), mặc định bo góc mềm
/// `DWMWCP_ROUND`, đồng bộ `DWMWA_USE_IMMERSIVE_DARK_MODE`, và áp DWM backdrop theo mức hiệu năng.
#[cfg(windows)]
pub fn apply_native_backdrop_hwnd(hwnd_raw: isize, theme: &str, material: &str) -> String {
    use windows::Win32::{
        Foundation::HWND,
        Graphics::Dwm::{
            DwmEnableBlurBehindWindow, DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMSBT_NONE,
            DWMSBT_TABBEDWINDOW, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
            DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
            DWM_BB_ENABLE, DWM_BLURBEHIND, DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE,
        },
    };

    if hwnd_raw == 0 {
        return "fallback".into();
    }

    let normalized = normalize_backdrop_material(material);
    let is_dark: u32 = if theme.eq_ignore_ascii_case("light") {
        0
    } else {
        1
    };
    let hwnd = HWND(hwnd_raw as *mut _);

    unsafe {
        // 1. Bo góc mềm chuẩn Windows 11 cho cửa sổ frameless
        let corner_pref: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner_pref as *const _ as *const _,
            std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );

        // 2. Đồng bộ chế độ Dark/Light của DWM cho viền bóng đổ & thanh tiêu đề hệ thống
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &is_dark as *const _ as *const _,
            std::mem::size_of::<u32>() as u32,
        );

        // 3. Tắt legacy blur-behind để không tốn GPU trên Windows 10/11
        let disable_bb = DWM_BLURBEHIND {
            dwFlags: DWM_BB_ENABLE,
            fEnable: false.into(),
            ..Default::default()
        };
        let _ = DwmEnableBlurBehindWindow(hwnd, &disable_bb);

        // 4. Chế độ Đặc (Solid / Máy yếu): tắt DWM System Backdrop
        if normalized == "solid" {
            let none_bt: DWM_SYSTEMBACKDROP_TYPE = DWMSBT_NONE;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                &none_bt as *const _ as *const _,
                std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
            );
            return "solid".into();
        }

        // 5. Gợi ý chất liệu DWM Windows 11 22H2+ (nếu OS hỗ trợ)
        let backdrop_type: DWM_SYSTEMBACKDROP_TYPE = match normalized {
            "acrylic" => DWMSBT_TRANSIENTWINDOW,
            "mica_alt" => DWMSBT_TABBEDWINDOW,
            "mica" => DWMSBT_MAINWINDOW,
            _ => DWMSBT_MAINWINDOW,
        };

        match DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop_type as *const _ as *const _,
            std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        ) {
            Ok(()) => normalized.into(),
            Err(_) => "fallback".into(),
        }
    }
}

#[cfg(not(windows))]
pub fn apply_native_backdrop_hwnd(_hwnd_raw: isize, _theme: &str, material: &str) -> String {
    if normalize_backdrop_material(material) == "solid" {
        "solid".into()
    } else {
        "fallback".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_spec_always_forces_solid_backdrop() {
        assert_eq!(resolve_effective_backdrop("low_spec", "acrylic"), "solid");
        assert_eq!(resolve_effective_backdrop("low_spec", "mica_alt"), "solid");
        assert_eq!(resolve_effective_backdrop("low_spec", "mica"), "solid");
    }

    #[test]
    fn balanced_downgrades_heavy_acrylic_to_mica() {
        assert_eq!(resolve_effective_backdrop("balanced", "acrylic"), "mica");
        assert_eq!(resolve_effective_backdrop("balanced", "mica_alt"), "mica_alt");
        assert_eq!(resolve_effective_backdrop("balanced", "solid"), "solid");
    }

    #[test]
    fn full_preserves_requested_material() {
        assert_eq!(resolve_effective_backdrop("full", "acrylic"), "acrylic");
        assert_eq!(resolve_effective_backdrop("full", "mica"), "mica");
    }
}
