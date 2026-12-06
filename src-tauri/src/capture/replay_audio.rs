//! 有限回放文件的AAC音轨：只换封装/解码，按一分钟PCM交给现有ASR；不按播放时间等待。
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy)]
struct BoxRef<'a> { kind: &'a [u8], data: &'a [u8] }

fn boxes(mut b: &[u8]) -> Result<Vec<BoxRef<'_>>, String> {
    let mut out = vec![];
    while !b.is_empty() {
        if b.len() < 8 { return Err("回放MP4盒子头不完整".into()); }
        let n = u32::from_be_bytes(b[..4].try_into().map_err(|_| "MP4头不完整")?);
        let (size, head) = if n == 1 {
            let x = b.get(8..16).ok_or("MP4扩展长度不完整")?;
            (usize::try_from(u64::from_be_bytes(x.try_into().map_err(|_| "MP4长度错误")?)).map_err(|_| "回放文件过大")?, 16)
        } else if n == 0 { (b.len(), 8) } else { (n as usize, 8) };
        if size < head || size > b.len() { return Err("回放MP4盒子越界或文件未下载完整".into()); }
        out.push(BoxRef { kind: &b[4..8], data: &b[head..size] });
        b = &b[size..];
    }
    Ok(out)
}
fn child<'a>(b: &'a [u8], name: &[u8]) -> Result<&'a [u8], String> {
    boxes(b)?.into_iter().find(|x| x.kind == name).map(|x| x.data).ok_or_else(|| format!("回放缺少{}音轨信息", String::from_utf8_lossy(name)))
}
fn u32_at(b: &[u8], at: usize) -> Result<u32, String> {
    Ok(u32::from_be_bytes(b.get(at..at.checked_add(4).ok_or("MP4长度溢出")?).ok_or("MP4表不完整")?.try_into().map_err(|_| "MP4整数不完整")?))
}

fn asc(b: &[u8], depth: u8) -> Result<Vec<u8>, String> {
    if depth > 4 { return Err("AAC描述嵌套过深".into()); }
    let mut pos = 0;
    while pos < b.len() {
        let tag = b[pos]; pos += 1;
        let mut len = 0usize;
        let mut complete = false;
        for _ in 0..4 {
            let n = *b.get(pos).ok_or("AAC描述长度缺失")?; pos += 1;
            len = (len << 7) | (n as usize & 127);
            if n & 128 == 0 { complete = true; break; }
        }
        if !complete { return Err("AAC描述长度无效".into()); }
        let end = pos.checked_add(len).ok_or("AAC描述溢出")?;
        let data = b.get(pos..end).ok_or("AAC描述越界")?;
        if tag == 5 && data.len() >= 2 { return Ok(data.to_vec()); }
        let skip = match tag {
            3 => {
                let flags = *data.get(2).ok_or("AAC ES描述不完整")?;
                let mut skip = 3usize;
                if flags & 128 != 0 { skip += 2; }
                if flags & 64 != 0 { skip += 1 + *data.get(skip).ok_or("AAC URL描述不完整")? as usize; }
                if flags & 32 != 0 { skip += 2; }
                Some(skip)
            }
            4 => Some(13),
            _ => None,
        };
        if let Some(skip) = skip {
            if let Some(rest) = data.get(skip..) { if let Ok(v) = asc(rest, depth+1) { return Ok(v); } }
        }
        pos = end;
    }
    Err("回放没有AAC解码配置".into())
}

fn audio_table(b: &[u8]) -> Result<(Vec<u8>, Vec<(usize, usize)>), String> {
    let moov = child(b, b"moov")?;
    let mut track = None;
    for t in boxes(moov)?.into_iter().filter(|t| t.kind == b"trak") {
        let mdia = child(t.data, b"mdia")?;
        if child(mdia, b"hdlr")?.get(8..12) == Some(b"soun".as_slice()) { track = Some(mdia); break; }
    }
    let stbl = child(child(track.ok_or("回放没有声音轨道")?, b"minf")?, b"stbl")?;
    let stsd = child(stbl, b"stsd")?;
    let entries = boxes(stsd.get(8..).ok_or("AAC样本描述缺失")?)?;
    if entries.len() != 1 || entries[0].kind != b"mp4a" { return Err("回放声音编码不是AAC".into()); }
    let entry = entries[0].data;
    let version = entry.get(8..10).ok_or("AAC音轨头不完整")?;
    let extra = match version { [0,0] => 28, [0,1] => 44, _ => return Err("AAC音轨版本暂不支持".into()) };
    let esds = child(entry.get(extra..).ok_or("AAC音轨缺少配置")?, b"esds")?;
    let cfg = asc(esds.get(4..).ok_or("AAC配置不完整")?, 0)?;
    let stsz = child(stbl, b"stsz")?;
    let constant = u32_at(stsz, 4)? as usize;
    let count = u32_at(stsz, 8)? as usize;
    if count == 0 || count > 2_000_000 { return Err("回放样本表为空或过大".into()); }
    let sizes: Vec<usize> = if constant != 0 { vec![constant; count] } else {
        (0..count).map(|i| u32_at(stsz, 12 + i*4).map(|v|v as usize)).collect::<Result<_,_>>()?
    };
    let stsc = child(stbl, b"stsc")?;
    let nsc = u32_at(stsc, 4)? as usize;
    if nsc == 0 || nsc > count { return Err("回放分块表无效".into()); }
    let rules: Vec<(usize, usize)> = (0..nsc).map(|i| {
        let at = 8 + i*12;
        if u32_at(stsc, at+8)? != 1 { return Err("回放包含多个音频描述".into()); }
        Ok((u32_at(stsc, at)? as usize, u32_at(stsc, at+4)? as usize))
    }).collect::<Result<_,String>>()?;
    if rules[0].0 != 1 || rules.iter().any(|r|r.1 == 0) || rules.windows(2).any(|w|w[0].0 >= w[1].0) { return Err("回放分块顺序无效".into()); }
    let (offsets, wide) = match child(stbl, b"stco") { Ok(c)=>(c,false), Err(_)=>(child(stbl,b"co64")?,true) };
    let nc = u32_at(offsets,4)? as usize;
    if nc == 0 || nc > count { return Err("回放块数量无效".into()); }
    let mut result = Vec::with_capacity(count);
    let mut sample = 0;
    let mut rule = 0;
    for i in 0..nc {
        while rule+1 < rules.len() && rules[rule+1].0 <= i+1 { rule+=1; }
        let mut off = if wide {
            let x = offsets.get(8+i*8..16+i*8).ok_or("回放64位偏移表不完整")?;
            usize::try_from(u64::from_be_bytes(x.try_into().map_err(|_|"回放偏移错误")?)).map_err(|_|"回放偏移过大")?
        } else { u32_at(offsets,8+i*4)? as usize };
        for _ in 0..rules[rule].1 {
            let size = *sizes.get(sample).ok_or("回放分块样本数量不符")?;
            let end = off.checked_add(size).ok_or("回放样本偏移溢出")?;
            if b.get(off..end).is_none() || size == 0 { return Err("回放音频样本越界".into()); }
            result.push((off,size)); off=end; sample+=1;
        }
    }
    if sample != count { return Err("回放音频样本不完整".into()); }
    Ok((cfg,result))
}

/// 分段回放（HLS）的一段 MPEG-TS：把声音那一路 PES 里的 ADTS 字节接到 out 后面。画面不留。
/// 声音帧会跨包、跨段，所以只管按顺序接字节，帧边界留给 adts_frame 认。
pub(crate) fn ts_audio(seg: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
    let mut at = seg.iter().position(|b| *b == 0x47).ok_or("回放分段不是 MPEG-TS，暂不支持这种分段格式")?;
    let mut pid_audio: Option<u16> = None;
    while at + 188 <= seg.len() {
        let p = &seg[at..at + 188];
        if p[0] != 0x47 { at += 1; continue; }   // 失步：往后找下一个同步字节
        at += 188;
        let pid = (((p[1] & 0x1f) as u16) << 8) | p[2] as u16;
        let start = match (p[3] >> 4) & 3 { 1 => 4, 3 => 5 + p[4] as usize, _ => continue };
        let Some(pl) = p.get(start..).filter(|x| !x.is_empty()) else { continue };
        if p[1] & 0x40 != 0 {
            // 一个 PES 包的开头：00 00 01 + 流编号；0xC0~0xDF 是声音
            if pl.len() >= 9 && pl[..3] == [0, 0, 1] && (0xc0..=0xdf).contains(&pl[3]) {
                if pid_audio.is_none() { pid_audio = Some(pid); }
                if pid_audio == Some(pid) { if let Some(body) = pl.get(9 + pl[8] as usize..) { out.extend_from_slice(body); } }
            }
        } else if pid_audio == Some(pid) { out.extend_from_slice(pl); }
    }
    Ok(())
}
/// b 开头是一个完整的 ADTS 帧时，返回（解码配置两字节, 帧头长, 整帧长）
fn adts_frame(b: &[u8]) -> Option<([u8; 2], usize, usize)> {
    if b.len() < 7 || b[0] != 0xff || b[1] & 0xf6 != 0xf0 { return None; }
    let (kind, rate, ch) = ((b[2] >> 6) + 1, (b[2] >> 2) & 15, ((b[2] & 1) << 2) | (b[3] >> 6));
    let len = (((b[3] & 3) as usize) << 11) | ((b[4] as usize) << 3) | (b[5] >> 5) as usize;
    let head = if b[1] & 1 == 1 { 7 } else { 9 };
    if rate > 12 || len <= head || len > b.len() { return None; }
    Some(([(kind << 3) | (rate >> 1), ((rate & 1) << 7) | (ch << 3)], head, len))
}

/// 解析与转写通过有界通道串联；回调会反压，不积攒整场PCM。
pub(crate) fn decode(path: &Path, audio: &Path, stop: &AtomicBool, mut put: impl FnMut(Vec<i16>) -> Result<(),String>) -> Result<f64,String> {
    let file = std::fs::File::open(path).map_err(|e|e.to_string())?;
    // SAFETY: 输入是下载完成后原子更名的专属回放文件；本任务处理期间不改写它。
    let map = unsafe { memmap2::Mmap::map(&file) }.map_err(|e|e.to_string())?;
    let mut decoder = crate::live::Flv::default();
    let mut output = std::io::BufWriter::new(std::fs::File::create(audio).map_err(|e|e.to_string())?);
    let mut pcm = vec![];
    let mut total = 0usize;
    let mut accept = |pcm:&mut Vec<i16>, aac:Vec<u8>| -> Result<(),String> {
        output.write_all(&aac).map_err(|e|e.to_string())?;
        if pcm.len() >= 60*16000 {
            total += pcm.len(); put(std::mem::take(pcm))?;
        }
        Ok(())
    };
    if map.starts_with(b"FLV") {
        for bytes in map.chunks(64*1024) {
            if stop.load(Ordering::Relaxed) { return Err("已暂停处理回放".into()); }
            let mut aac=vec![]; decoder.feed(bytes,&mut pcm,&mut aac)?; accept(&mut pcm,aac)?;
        }
    } else if adts_frame(&map).is_some() {
        // 分段回放下载时已经只留了声音（ADTS）：逐帧喂给同一个解码器；中途采样率 / 声道变了就重新给一次配置
        let (mut at, mut cfg) = (0usize, [0u8; 2]);
        while at < map.len() {
            if stop.load(Ordering::Relaxed) { return Err("已暂停处理回放".into()); }
            let Some((c, head, len)) = adts_frame(&map[at..]) else { at += 1; continue };   // 帧不完整或失步：往后找
            if c != cfg { cfg = c; decoder.audio(&[0xaf, 0, c[0], c[1]], &mut pcm, &mut vec![]); }
            let mut tag = Vec::with_capacity(len - head + 2); tag.extend([0xaf, 1]); tag.extend_from_slice(&map[at + head..at + len]);
            let mut aac = vec![]; decoder.audio(&tag, &mut pcm, &mut aac); accept(&mut pcm, aac)?;
            at += len;
        }
    } else {
        let (cfg,frames)=audio_table(&map)?;
        let mut tag=vec![0xaf,0]; tag.extend(cfg);
        decoder.audio(&tag,&mut pcm,&mut vec![]);
        for (off,len) in frames {
            if stop.load(Ordering::Relaxed) { return Err("已暂停处理回放".into()); }
            let mut tag=Vec::with_capacity(len+2); tag.extend([0xaf,1]);tag.extend_from_slice(&map[off..off+len]);
            let mut aac=vec![];decoder.audio(&tag,&mut pcm,&mut aac);accept(&mut pcm,aac)?;
        }
    }
    drop(accept);
    output.flush().map_err(|e|e.to_string())?;
    total+=pcm.len(); if !pcm.is_empty() { put(pcm)?; }
    if total == 0 { return Err("回放没有解出可转写的声音".into()); }
    Ok(total as f64/16000.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_boxes_and_descriptors_are_rejected() {
        for b in [vec![0;7],vec![0,0,0,1,109,111,111,118],vec![0,0,0,100,109,111,111,118]] { assert!(boxes(&b).is_err()); }
        assert!(asc(&[5,127,1,2],0).is_err());
        assert_eq!(asc(&[5,2,0x12,0x10],0).unwrap(),vec![0x12,0x10]);
        assert!(audio_table(&[0,0,0,8,b'f',b't',b'y',b'p']).is_err());
    }
    #[test]
    fn ts_audio_joins_pes_payload_and_adts_header_is_read() {
        // 一个 ADTS 帧（AAC-LC 44.1k 双声道，7 字节头 + 3 字节内容）拆在两个 TS 包里；中间夹一个画面包
        let frame = [0xff, 0xf1, 0x50, 0x80, 0x01, 0x40, 0xfc, 1, 2, 3];
        let pkt = |pid: u16, start: bool, payload: &[u8]| { let mut p = vec![0x47, (if start { 0x40 } else { 0 }) | (pid >> 8) as u8, pid as u8, 0x10]; p.extend_from_slice(payload); p.resize(188, 0xff); p };
        let mut pes = vec![0, 0, 1, 0xc0, 0, 0, 0x80, 0, 0]; pes.extend_from_slice(&frame[..6]);
        let mut first = pkt(0x101, true, &pes); first.truncate(4 + pes.len()); first.resize(188, 0);   // 用填充字段把包补满，不能把填充当声音
        first[3] = 0x30; let pad = 188 - 4 - 1 - pes.len(); let mut a = first[..4].to_vec(); a.push(pad as u8); a.extend(std::iter::repeat(0xff).take(pad)); a.extend_from_slice(&pes);
        let mut video = vec![0, 0, 1, 0xe0, 0, 0, 0x80, 0, 0]; video.extend([9; 20]);
        let mut rest = vec![0x47, 0x01, 0x01, 0x30, (188 - 4 - 1 - 4) as u8]; rest.extend(std::iter::repeat(0xff).take(188 - 4 - 1 - 4)); rest.extend_from_slice(&frame[6..]);
        let seg = [a, pkt(0x100, true, &video), rest].concat();
        let mut out = vec![]; ts_audio(&seg, &mut out).unwrap();
        assert_eq!(out, frame);
        assert_eq!(adts_frame(&out), Some(([0x12, 0x10], 7, 10)));
        assert!(ts_audio(b"<html>", &mut vec![]).is_err());
        assert!(adts_frame(&frame[..9]).is_none(), "帧不完整不能当成一帧");
    }
    /// 真实分段自检：NUTTLE_TS_SAMPLE 指向一段下载好的 .ts 时才跑，看能不能解出声音
    #[test]
    fn real_ts_segment_decodes() {
        let Ok(p) = std::env::var("NUTTLE_TS_SAMPLE") else { return };
        let mut adts = vec![]; ts_audio(&std::fs::read(&p).unwrap(), &mut adts).unwrap();
        let dir = std::env::temp_dir().join(format!("nuttle-ts-{}", std::process::id())); std::fs::create_dir_all(&dir).unwrap();
        let (src, aac) = (dir.join("a.adts"), dir.join("a.aac")); std::fs::write(&src, &adts).unwrap();
        let mut n = 0usize; let secs = decode(&src, &aac, &AtomicBool::new(false), |pcm| { n += pcm.len(); Ok(()) }).unwrap();
        println!("adts {} bytes -> {:.2}s pcm, aac {} bytes", adts.len(), secs, std::fs::metadata(&aac).unwrap().len());
        let _ = std::fs::remove_dir_all(&dir);
        assert!(secs > 1.0 && n > 16000);
    }
}
