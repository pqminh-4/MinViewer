/// Chuyển đổi khung hình BGRA (từ DXGI / GDI Windows) sang không gian màu phẳng I420 (YUV 4:2:0)
/// theo chuẩn BT.601 số nguyên tốc độ cao (xử lý theo cặp dòng 2x2 pixel tránh cấp phát bộ nhớ lại).
pub fn bgra_to_i420_into(
    bgra: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    yuv_out: &mut Vec<u8>,
) {
    if width == 0 || height == 0 || stride < width * 4 {
        return;
    }
    let y_size = width * height;
    let uv_width = width / 2;
    let uv_height = height / 2;
    let uv_size = uv_width * uv_height;
    let total_len = y_size + 2 * uv_size;
    if bgra.len() < stride * (height - 1) + width * 4 {
        return;
    }

    if yuv_out.len() != total_len {
        yuv_out.resize(total_len, 0);
    }

    let (y_plane, uv_planes) = yuv_out.split_at_mut(y_size);
    let (u_plane, v_plane) = uv_planes.split_at_mut(uv_size);

    for row_pair in 0..uv_height {
        let y0 = row_pair * 2;
        let y1 = y0 + 1;
        let src_row0 = &bgra[y0 * stride..y0 * stride + width * 4];
        let src_row1 = &bgra[y1 * stride..y1 * stride + width * 4];
        let (dst_y0, dst_y1) = y_plane[y0 * width..(y1 + 1) * width].split_at_mut(width);
        let dst_u = &mut u_plane[row_pair * uv_width..(row_pair + 1) * uv_width];
        let dst_v = &mut v_plane[row_pair * uv_width..(row_pair + 1) * uv_width];

        for col_pair in 0..uv_width {
            let x0 = col_pair * 2;
            let p00 = &src_row0[x0 * 4..x0 * 4 + 4];
            let p01 = &src_row0[(x0 + 1) * 4..(x0 + 1) * 4 + 4];
            let p10 = &src_row1[x0 * 4..x0 * 4 + 4];
            let p11 = &src_row1[(x0 + 1) * 4..(x0 + 1) * 4 + 4];

            let (b00, g00, r00) = (p00[0] as i32, p00[1] as i32, p00[2] as i32);
            let (b01, g01, r01) = (p01[0] as i32, p01[1] as i32, p01[2] as i32);
            let (b10, g10, r10) = (p10[0] as i32, p10[1] as i32, p10[2] as i32);
            let (b11, g11, r11) = (p11[0] as i32, p11[1] as i32, p11[2] as i32);

            dst_y0[x0] = (((66 * r00 + 129 * g00 + 25 * b00 + 128) >> 8) + 16).clamp(16, 235) as u8;
            dst_y0[x0 + 1] =
                (((66 * r01 + 129 * g01 + 25 * b01 + 128) >> 8) + 16).clamp(16, 235) as u8;
            dst_y1[x0] = (((66 * r10 + 129 * g10 + 25 * b10 + 128) >> 8) + 16).clamp(16, 235) as u8;
            dst_y1[x0 + 1] =
                (((66 * r11 + 129 * g11 + 25 * b11 + 128) >> 8) + 16).clamp(16, 235) as u8;

            let r_avg = (r00 + r01 + r10 + r11 + 2) >> 2;
            let g_avg = (g00 + g01 + g10 + g11 + 2) >> 2;
            let b_avg = (b00 + b01 + b10 + b11 + 2) >> 2;

            dst_u[col_pair] =
                (((-38 * r_avg - 74 * g_avg + 112 * b_avg + 128) >> 8) + 128).clamp(16, 240) as u8;
            dst_v[col_pair] =
                (((112 * r_avg - 94 * g_avg - 18 * b_avg + 128) >> 8) + 128).clamp(16, 240) as u8;
        }
    }
}

/// Trích xuất một vùng hình chữ nhật từ bộ đệm BGRA sang RGB 24-bit phục vụ bộ nén JPEG sắc nét
pub fn extract_bgra_rect_to_rgb(
    bgra: &[u8],
    stride: usize,
    rect_x: usize,
    rect_y: usize,
    rect_w: usize,
    rect_h: usize,
    rgb_out: &mut Vec<u8>,
) {
    let needed = rect_w * rect_h * 3;
    rgb_out.clear();
    if rgb_out.capacity() < needed {
        rgb_out.reserve(needed);
    }
    for row in 0..rect_h {
        let src_line = &bgra[(rect_y + row) * stride + rect_x * 4
            ..(rect_y + row) * stride + (rect_x + rect_w) * 4];
        for px in src_line.as_chunks::<4>().0 {
            rgb_out.push(px[2]); // R
            rgb_out.push(px[1]); // G
            rgb_out.push(px[0]); // B
        }
    }
}

/// Chuyển đổi mặt phẳng YUV 4:2:0 (có thể có stride padding từ OpenH264) sang bộ đệm RGBA8 (BT.601).
#[cfg(feature = "native-render")]
#[allow(clippy::too_many_arguments)]
pub fn yuv420_to_rgba_into(
    y_plane: &[u8],
    u_plane: &[u8],
    v_plane: &[u8],
    y_stride: usize,
    u_stride: usize,
    v_stride: usize,
    width: usize,
    height: usize,
    rgba_out: &mut Vec<u8>,
) {
    if width == 0 || height == 0 {
        return;
    }
    let uv_w = width.div_ceil(2);
    let uv_h = height.div_ceil(2);
    if y_plane.len() < (height - 1) * y_stride + width
        || u_plane.len() < (uv_h - 1) * u_stride + uv_w
        || v_plane.len() < (uv_h - 1) * v_stride + uv_w
    {
        return;
    }
    let needed = width * height * 4;
    if rgba_out.len() != needed {
        rgba_out.resize(needed, 255);
    }

    for row in 0..height {
        let y_row = &y_plane[row * y_stride..row * y_stride + width];
        let uv_row_idx = row >> 1;
        let u_row = &u_plane[uv_row_idx * u_stride..uv_row_idx * u_stride + width.div_ceil(2)];
        let v_row = &v_plane[uv_row_idx * v_stride..uv_row_idx * v_stride + width.div_ceil(2)];
        let dst_row = &mut rgba_out[row * width * 4..(row + 1) * width * 4];

        for col in 0..width {
            let c = (y_row[col] as i32 - 16).max(0);
            let d = u_row[col >> 1] as i32 - 128;
            let e = v_row[col >> 1] as i32 - 128;

            let c298 = 298 * c + 128;
            let r = ((c298 + 409 * e) >> 8).clamp(0, 255) as u8;
            let g = ((c298 - 100 * d - 208 * e) >> 8).clamp(0, 255) as u8;
            let b = ((c298 + 516 * d) >> 8).clamp(0, 255) as u8;

            let off = col * 4;
            dst_row[off] = r;
            dst_row[off + 1] = g;
            dst_row[off + 2] = b;
            dst_row[off + 3] = 255;
        }
    }
}

/// Ghi đè con trỏ phần cứng RGBA lên bộ đệm khung hình RGBA8 bằng phép hòa trộn Alpha (Alpha Blending).
#[cfg(feature = "native-render")]
#[allow(clippy::too_many_arguments)]
pub fn composite_cursor_rgba(
    frame_rgba: &mut [u8],
    frame_w: usize,
    frame_h: usize,
    cursor_rgba: &[u8],
    cursor_w: usize,
    cursor_h: usize,
    dst_x: i32,
    dst_y: i32,
) {
    if frame_w == 0 || frame_h == 0 || cursor_w == 0 || cursor_h == 0 {
        return;
    }
    if frame_rgba.len() < frame_w * frame_h * 4 || cursor_rgba.len() < cursor_w * cursor_h * 4 {
        return;
    }

    for cy in 0..cursor_h {
        let fy = dst_y + cy as i32;
        if fy < 0 || fy >= frame_h as i32 {
            continue;
        }
        let fy = fy as usize;
        for cx in 0..cursor_w {
            let fx = dst_x + cx as i32;
            if fx < 0 || fx >= frame_w as i32 {
                continue;
            }
            let fx = fx as usize;
            let src_off = (cy * cursor_w + cx) * 4;
            let a = cursor_rgba[src_off + 3] as u32;
            if a == 0 {
                continue;
            }
            let dst_off = (fy * frame_w + fx) * 4;
            if a == 255 {
                frame_rgba[dst_off] = cursor_rgba[src_off];
                frame_rgba[dst_off + 1] = cursor_rgba[src_off + 1];
                frame_rgba[dst_off + 2] = cursor_rgba[src_off + 2];
                frame_rgba[dst_off + 3] = 255;
            } else {
                let inv_a = 255 - a;
                frame_rgba[dst_off] = ((cursor_rgba[src_off] as u32 * a
                    + frame_rgba[dst_off] as u32 * inv_a
                    + 127)
                    / 255) as u8;
                frame_rgba[dst_off + 1] = ((cursor_rgba[src_off + 1] as u32 * a
                    + frame_rgba[dst_off + 1] as u32 * inv_a
                    + 127)
                    / 255) as u8;
                frame_rgba[dst_off + 2] = ((cursor_rgba[src_off + 2] as u32 * a
                    + frame_rgba[dst_off + 2] as u32 * inv_a
                    + 127)
                    / 255) as u8;
                frame_rgba[dst_off + 3] = 255;
            }
        }
    }
}
