//! 微信语音（SILK v3）解码成 WAV。C 源码在 vendor/silk，build.rs 编进来

use std::ffi::{c_int, c_void};

#[repr(C)]
struct DecControl {
    api_sample_rate: i32,
    frame_size: c_int,
    frames_per_packet: c_int,
    more_internal_decoder_frames: c_int,
    in_band_fec_offset: c_int,
}

extern "C" {
    fn SKP_Silk_SDK_Get_Decoder_Size(size: *mut i32) -> c_int;
    fn SKP_Silk_SDK_InitDecoder(state: *mut c_void) -> c_int;
    fn SKP_Silk_SDK_Decode(state: *mut c_void, ctl: *mut DecControl, lost: c_int, data: *const u8, n: c_int, out: *mut i16, n_out: *mut i16) -> c_int;
}

/// 16k 单声道：够听清人声，本机转写也要 16k
pub const RATE: i32 = 16000;

/// 微信的 silk：可能多一个 0x02 头，接 "#!SILK_V3"，之后每包 = 2 字节小端长度 + 数据，长度 0xFFFF 或不够即结束
pub fn decode(src: &[u8]) -> Result<Vec<i16>, String> {
    let src = src.strip_prefix(b"\x02").unwrap_or(src);
    let mut rest = src.strip_prefix(b"#!SILK_V3").ok_or("不是 SILK 语音")?;
    let mut size = 0i32;
    let mut out = vec![];
    // 一包最多 5 帧、每帧 20 毫秒
    let mut buf = vec![0i16; (RATE as usize / 1000) * 20 * 5];
    unsafe {
        if SKP_Silk_SDK_Get_Decoder_Size(&mut size) != 0 {
            return Err("SILK 解码器初始化失败".into());
        }
        let mut state = vec![0u8; size as usize];
        let st = state.as_mut_ptr() as *mut c_void;
        if SKP_Silk_SDK_InitDecoder(st) != 0 {
            return Err("SILK 解码器初始化失败".into());
        }
        let mut ctl = DecControl { api_sample_rate: RATE, frame_size: 0, frames_per_packet: 1, more_internal_decoder_frames: 0, in_band_fec_offset: 0 };
        while rest.len() >= 2 {
            let n = i16::from_le_bytes([rest[0], rest[1]]);
            if n <= 0 || rest.len() < 2 + n as usize {
                break;
            }
            let pkt = &rest[2..2 + n as usize];
            rest = &rest[2 + n as usize..];
            let mut at = 0usize;
            loop {
                let mut len: i16 = (buf.len() - at) as i16;
                if SKP_Silk_SDK_Decode(st, &mut ctl, 0, pkt.as_ptr(), n as c_int, buf[at..].as_mut_ptr(), &mut len) != 0 {
                    return Err("SILK 语音解码出错".into());
                }
                at += len.max(0) as usize;
                if ctl.more_internal_decoder_frames == 0 || at >= buf.len() {
                    break;
                }
            }
            out.extend_from_slice(&buf[..at]);
        }
    }
    if out.is_empty() {
        return Err("语音是空的".into());
    }
    Ok(out)
}

/// PCM 包成 WAV（16 位单声道）
pub fn wav(pcm: &[i16]) -> Vec<u8> {
    let data = (pcm.len() * 2) as u32;
    let mut w = Vec::with_capacity(44 + data as usize);
    w.extend(b"RIFF");
    w.extend((36 + data).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    w.extend(1u16.to_le_bytes());
    w.extend(1u16.to_le_bytes());
    w.extend((RATE as u32).to_le_bytes());
    w.extend((RATE as u32 * 2).to_le_bytes());
    w.extend(2u16.to_le_bytes());
    w.extend(16u16.to_le_bytes());
    w.extend(b"data");
    w.extend(data.to_le_bytes());
    for s in pcm {
        w.extend(s.to_le_bytes());
    }
    w
}
