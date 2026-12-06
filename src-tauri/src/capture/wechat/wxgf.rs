//! 微信自家的 wxgf 图片：聊天原图、表情常是这个格式，浏览器显示不了。
//! 结构按公开的逆向（sjzar/chatlog、ppwwyyxx/wechat-dump）：`wxgf` + 头长 1 字节 + …，之后若干段
//! 「4 字节大端长度 + HEVC Annex-B 码流」。静态图取最大那段；动图（最大那段不到全文件 60%）是遮罩与画面交替，取第 2 段。
//! 用纯 Rust 的 rusty_h265 解第一帧，转成 PNG。动图只给第一帧。

/// (起点, 长度)：长度写在起始码前 4 字节，从起始码算起
fn parts(d: &[u8]) -> Vec<(usize, usize)> {
    let mut out = vec![];
    let mut at = *d.get(4).unwrap_or(&0) as usize;
    while at + 4 <= d.len() {
        let Some(i) = d[at..].windows(4).position(|w| w == [0, 0, 0, 1]).map(|i| i + at) else { break };
        let len = if i >= 4 { u32::from_be_bytes([d[i - 4], d[i - 3], d[i - 2], d[i - 1]]) as usize } else { 0 };
        if len == 0 || i + len > d.len() {
            at = i + 1;
            continue;
        }
        out.push((i, len));
        at = i + len;
    }
    out
}

/// 要解的那段码流；分段认不出时从第一个起始码到结尾
fn payload(d: &[u8]) -> Option<&[u8]> {
    if !d.starts_with(b"wxgf") {
        return None;
    }
    let ps = parts(d);
    let pick = match ps.iter().max_by_key(|p| p.1) {
        Some(big) if ps.len() > 1 && big.1 * 10 < d.len() * 6 => ps[1],
        Some(big) => *big,
        None => {
            let i = d.windows(4).position(|w| w == [0, 0, 0, 1])?;
            (i, d.len() - i)
        }
    };
    Some(&d[pick.0..pick.0 + pick.1])
}

/// 解第一帧 → PNG。解不了（码流不对、10 bit 以外的扩展档次）返回 None
pub fn to_png(d: &[u8]) -> Option<Vec<u8>> {
    let mut dec = rusty_h265::Decoder::new();
    dec.push_annexb(payload(d)?, None).ok()?;
    dec.flush();
    let f = dec.next_frame().ok()?;
    let p = &f.picture;
    let (cx, cy, w, h) = p.crop;
    if w == 0 || h == 0 {
        return None;
    }
    let (sl, sc) = (p.bit_depth_luma.saturating_sub(8), p.bit_depth_chroma.saturating_sub(8));
    let (sx, sy) = match p.chroma_format_idc {
        1 => (2, 2),
        2 => (2, 1),
        _ => (1, 1),
    };
    let mono = p.chroma_format_idc == 0;
    let mut rgb = Vec::with_capacity(w * h * 3);
    // 全范围 BT.601（同 JPEG）：拿微信自己的缩略图比对过，按有限范围转会暗处更暗、亮处更亮。
    // ponytail: 码流里的色彩说明（VUI）没读；整数运算，开发版里也不慢
    let px = |v: i32| v.clamp(0, 255) as u8;
    for y in cy..cy + h {
        let (ly, cyy) = (p.planes[0].row(y), y / sy);
        for (x, &lv) in ly.iter().enumerate().skip(cx).take(w) {
            let l = (lv >> sl) as i32;
            let (u, v) = if mono { (0, 0) } else { ((p.planes[1].get(x / sx, cyy) >> sc) as i32 - 128, (p.planes[2].get(x / sx, cyy) >> sc) as i32 - 128) };
            rgb.extend([px(l + ((91_881 * v) >> 16)), px(l - ((22_554 * u + 46_802 * v) >> 16)), px(l + ((116_130 * u) >> 16))]);
        }
    }
    let mut out = vec![];
    let mut e = png::Encoder::new(&mut out, w as u32, h as u32);
    e.set_color(png::ColorType::Rgb);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::Fast);
    e.write_header().ok()?.write_image_data(&rgb).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_image_partition() {
        // 头 6 字节，两段：小遮罩 8 字节、画面 40 字节（大于全文件 60%，按静态图取最大那段）
        let mut d = b"wxgf\x06\x00".to_vec();
        for n in [8usize, 40] {
            d.extend((n as u32).to_be_bytes());
            d.extend([0, 0, 0, 1]);
            d.extend(vec![n as u8; n - 4]);
        }
        assert_eq!(parts(&d), vec![(10, 8), (22, 40)]);
        assert_eq!(payload(&d).unwrap().len(), 40);
        assert!(payload(b"\x89PNG").is_none());
        assert!(to_png(&d).is_none(), "不是真码流：解不出来就给 None，不崩");
    }
}
