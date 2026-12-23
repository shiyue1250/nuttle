//! 音画合并：把「只有画面」和「只有声音」的两个分片 MP4（CMAF / fMP4，各一条轨道）合成一个能直接播放的 MP4。
//! Reddit 视频（v.redd.it 的 CMAF_<清晰度>.mp4 + CMAF_AUDIO_<码率>.mp4）就是这种形态；不用 ffmpeg，只重排盒子：
//!   ftyp（取画面的）+ moov（mvhd + 画面 trak + 声音 trak + mvex 两个 trex）+ 两路 moof/mdat 按时间交错。
//! 声音轨道改成 track_ID 2；moof 的序号重新编号；sidx 丢掉（它记的是原文件里的偏移）。
//! 只接受「trun 偏移相对 moof」的分片（CMAF 规定如此）；带绝对偏移（base-data-offset）的直接报错，不出坏文件。

struct Bx<'a> {
    typ: [u8; 4],
    raw: &'a [u8], // 整个盒子（含头）
    hdr: usize,
}

fn boxes(b: &[u8]) -> Result<Vec<Bx<'_>>, String> {
    let mut out = vec![];
    let mut off = 0;
    while off + 8 <= b.len() {
        let mut size = u32::from_be_bytes(b[off..off + 4].try_into().unwrap()) as usize;
        let mut hdr = 8;
        if size == 1 {
            if off + 16 > b.len() {
                return Err("MP4 盒子头不完整".into());
            }
            size = u64::from_be_bytes(b[off + 8..off + 16].try_into().unwrap()) as usize;
            hdr = 16;
        } else if size == 0 {
            size = b.len() - off;
        }
        if size < hdr || size > b.len() - off {
            return Err("MP4 盒子长度无效（文件可能不完整）".into());
        }
        let typ: [u8; 4] = b[off + 4..off + 8].try_into().unwrap();
        // 后面直接按偏移读写这些盒子的字段：体长不够就当文件坏了，不能越界 panic
        let need = match &typ {
            b"tkhd" | b"mdhd" => 24,
            b"tfdt" if size > hdr && b[off + hdr] == 1 => 12,
            b"tfhd" | b"tfdt" | b"trex" => 8,
            _ => 0,
        };
        if size - hdr < need {
            return Err("MP4 盒子内容不完整".into());
        }
        out.push(Bx { typ, raw: &b[off..off + size], hdr });
        off += size;
    }
    Ok(out)
}

fn kids<'a>(b: &'a Bx) -> Result<Vec<Bx<'a>>, String> {
    boxes(&b.raw[b.hdr..])
}

fn find<'a>(list: &'a [Bx<'a>], t: &[u8; 4]) -> Option<&'a Bx<'a>> {
    list.iter().find(|x| &x.typ == t)
}

/// 用新的子盒子重新包一个盒子
fn wrap(typ: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    v.extend_from_slice(typ);
    v.extend_from_slice(body);
    v
}

fn put_u32(v: &mut [u8], at: usize, x: u32) {
    v[at..at + 4].copy_from_slice(&x.to_be_bytes());
}

/// trak 里的 tkhd 改 track_ID；顺带取出 mdhd 的 timescale（算时间用）
fn retrack(trak: &Bx, id: u32) -> Result<(Vec<u8>, u32), String> {
    let mut out = trak.raw.to_vec();
    let base = trak.hdr;
    let list = kids(trak)?;
    let mut pos = base;
    let mut timescale = 0;
    for k in &list {
        if &k.typ == b"tkhd" {
            let v = k.raw[k.hdr];
            put_u32(&mut out, pos + k.hdr + if v == 1 { 20 } else { 12 }, id);
        }
        if &k.typ == b"mdia" {
            if let Some(m) = find(&kids(k)?, b"mdhd") {
                let v = m.raw[m.hdr];
                let at = m.hdr + if v == 1 { 20 } else { 12 };
                timescale = u32::from_be_bytes(m.raw[at..at + 4].try_into().unwrap());
            }
        }
        pos += k.raw.len();
    }
    if timescale == 0 {
        return Err("轨道缺少 mdhd".into());
    }
    Ok((out, timescale))
}

struct Frag<'a> {
    t: f64, // 片段起点（秒），用于交错
    moof: Vec<u8>,
    mdat: &'a [u8], // 借输入里的那一段，不拷贝（媒体数据就是视频本身的大小）
}

/// 取出一路的全部 moof+mdat，把 tfhd 的 track_ID 改成 id
fn frags<'a>(list: &[Bx<'a>], id: u32, timescale: u32) -> Result<Vec<Frag<'a>>, String> {
    let mut out = vec![];
    let mut i = 0;
    while i < list.len() {
        if &list[i].typ != b"moof" {
            i += 1;
            continue;
        }
        let moof = &list[i];
        let mdat = list.get(i + 1).filter(|x| &x.typ == b"mdat").ok_or("moof 后面没有 mdat")?;
        let mut m = moof.raw.to_vec();
        let mut t = 0u64;
        let mut pos = moof.hdr;
        for k in kids(moof)? {
            if &k.typ == b"traf" {
                let mut tp = pos + k.hdr;
                for c in kids(&k)? {
                    if &c.typ == b"tfhd" {
                        let flags = u32::from_be_bytes([0, c.raw[c.hdr + 1], c.raw[c.hdr + 2], c.raw[c.hdr + 3]]);
                        if flags & 0x1 != 0 {
                            return Err("分片用了绝对偏移（base-data-offset），不能直接合并".into());
                        }
                        put_u32(&mut m, tp + c.hdr + 4, id);
                    }
                    if &c.typ == b"tfdt" {
                        let v = c.raw[c.hdr];
                        let at = c.hdr + 4;
                        t = if v == 1 { u64::from_be_bytes(c.raw[at..at + 8].try_into().unwrap()) } else { u32::from_be_bytes(c.raw[at..at + 4].try_into().unwrap()) as u64 };
                    }
                    tp += c.raw.len();
                }
            }
            pos += k.raw.len();
        }
        out.push(Frag { t: t as f64 / timescale as f64, moof: m, mdat: mdat.raw });
        i += 2;
    }
    Ok(out)
}

#[cfg(test)]
pub fn merge(video: &[u8], audio: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = vec![];
    merge_to(video, audio, &mut out)?;
    Ok(out)
}

/// 合成一个 mp4，边合边写：原来输入、每段媒体数据、输出各一份在内存，几 GB 的视频峰值是文件大小的 3 倍
pub fn merge_to(video: &[u8], audio: &[u8], w: &mut impl std::io::Write) -> Result<(), String> {
    let (v, a) = (boxes(video)?, boxes(audio)?);
    let ftyp = find(&v, b"ftyp").ok_or("画面文件没有 ftyp")?;
    let (vm, am) = (find(&v, b"moov").ok_or("画面文件没有 moov")?, find(&a, b"moov").ok_or("声音文件没有 moov")?);
    let (vk, ak) = (kids(vm)?, kids(am)?);
    let (vtrak, atrak) = (find(&vk, b"trak").ok_or("画面没有轨道")?, find(&ak, b"trak").ok_or("声音没有轨道")?);
    let (vt, vts) = retrack(vtrak, 1)?;
    let (at, ats) = retrack(atrak, 2)?;
    let trex = |moov_kids: &[Bx], id: u32| -> Result<Vec<u8>, String> {
        let mvex = find(moov_kids, b"mvex").ok_or("不是分片 MP4（没有 mvex）")?;
        let k = kids(mvex)?;
        let t = find(&k, b"trex").ok_or("mvex 里没有 trex")?;
        let mut r = t.raw.to_vec();
        put_u32(&mut r, t.hdr + 4, id);
        Ok(r)
    };
    let mvex = wrap(b"mvex", &[trex(&vk, 1)?, trex(&ak, 2)?].concat());
    let mut mvhd = find(&vk, b"mvhd").ok_or("画面没有 mvhd")?.raw.to_vec();
    let n = mvhd.len();
    put_u32(&mut mvhd, n - 4, 3); // next_track_ID
    let mut moov = mvhd;
    moov.extend(vt);
    moov.extend(at);
    moov.extend(mvex);
    let mut all = frags(&v, 1, vts)?;
    all.extend(frags(&a, 2, ats)?);
    if all.is_empty() {
        return Err("没有媒体片段".into());
    }
    all.sort_by(|x, y| x.t.partial_cmp(&y.t).unwrap_or(std::cmp::Ordering::Equal));
    let io = |e: std::io::Error| e.to_string();
    w.write_all(ftyp.raw).map_err(io)?;
    w.write_all(&wrap(b"moov", &moov)).map_err(io)?;
    for (seq, f) in all.iter_mut().enumerate() {
        // mfhd 是 moof 的第一个子盒子：序号在 moof 头 + mfhd 头(8) + 版本标志(4) 处
        let mf = 8 + 8 + 4;
        if f.moof.len() < mf + 4 || &f.moof[12..16] != b"mfhd" {
            return Err("moof 结构无效".into());
        }
        put_u32(&mut f.moof, mf, seq as u32 + 1);
        w.write_all(&f.moof).map_err(io)?;
        w.write_all(f.mdat).map_err(io)?;
    }
    w.flush().map_err(io)
}

/// 把两个文件合成写到 out：输入按内存映射读（只读、是自己刚下好的 .part），输出边合边写
pub fn merge_files(video: &std::path::Path, audio: &std::path::Path, out: &std::path::Path) -> Result<(), String> {
    let map = |p: &std::path::Path| -> Result<memmap2::Mmap, String> {
        let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
        // SAFETY: 映射的是本次下载刚写完的临时文件，合并期间没有别人写它
        unsafe { memmap2::Mmap::map(&f) }.map_err(|e| e.to_string())
    };
    let (v, a) = (map(video)?, map(audio)?);
    let mut w = std::io::BufWriter::new(std::fs::File::create(out).map_err(|e| e.to_string())?);
    merge_to(&v, &a, &mut w)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(t: &[u8; 4], body: &[u8]) -> Vec<u8> {
        wrap(t, body)
    }
    fn full(t: &[u8; 4], ver: u8, flags: u32, body: &[u8]) -> Vec<u8> {
        let mut v = vec![ver];
        v.extend_from_slice(&flags.to_be_bytes()[1..]);
        v.extend_from_slice(body);
        wrap(t, &v)
    }
    /// 造一个最小的单轨分片 MP4：track_ID 固定 1，timescale ts，片段起点 starts
    fn fmp4(ts: u32, starts: &[u32]) -> Vec<u8> {
        let tkhd = full(b"tkhd", 0, 3, &[[0u8; 8].as_slice(), &1u32.to_be_bytes(), &[0u8; 68]].concat());
        let mdhd = full(b"mdhd", 0, 0, &[[0u8; 8].as_slice(), &ts.to_be_bytes(), &[0u8; 8]].concat());
        let trak = bx(b"trak", &[tkhd, bx(b"mdia", &mdhd)].concat());
        let mvhd = full(b"mvhd", 0, 0, &[[0u8; 92].as_slice(), &2u32.to_be_bytes()].concat());
        let trex = full(b"trex", 0, 0, &[1u32.to_be_bytes(), [0; 4], [0; 4], [0; 4], [0; 4]].concat());
        let mut f = bx(b"ftyp", b"iso6");
        f.extend(bx(b"moov", &[mvhd, trak, bx(b"mvex", &trex)].concat()));
        f.extend(bx(b"sidx", &[0u8; 12]));
        for (i, s) in starts.iter().enumerate() {
            let mfhd = full(b"mfhd", 0, 0, &(i as u32 + 1).to_be_bytes());
            let tfhd = full(b"tfhd", 0, 0x020000, &1u32.to_be_bytes());
            let tfdt = full(b"tfdt", 0, 0, &s.to_be_bytes());
            f.extend(bx(b"moof", &[mfhd, bx(b"traf", &[tfhd, tfdt].concat())].concat()));
            f.extend(bx(b"mdat", &[i as u8; 4]));
        }
        f
    }

    /// 按文件合（内存映射读、边合边写）和在内存里合，结果一字不差
    #[test]
    fn merge_files_matches_in_memory() {
        let d = std::env::temp_dir().join(format!("nuttle-merge-{}", std::process::id()));
        let _rm = crate::store::TempDir(d.clone());
        std::fs::create_dir_all(&d).unwrap();
        let (video, audio) = (fmp4(90000, &[0, 180000]), fmp4(48000, &[0, 48000, 96000]));
        std::fs::write(d.join("v"), &video).unwrap();
        std::fs::write(d.join("a"), &audio).unwrap();
        merge_files(&d.join("v"), &d.join("a"), &d.join("o")).unwrap();
        assert_eq!(std::fs::read(d.join("o")).unwrap(), merge(&video, &audio).unwrap());
    }

    #[test]
    fn merges_two_single_track_fragmented_mp4() {
        let video = fmp4(90000, &[0, 180000]); // 0s、2s
        let audio = fmp4(48000, &[0, 48000, 96000]); // 0s、1s、2s
        let out = merge(&video, &audio).unwrap();
        let top = boxes(&out).unwrap();
        let types: Vec<&[u8]> = top.iter().map(|b| b.typ.as_slice()).collect();
        assert_eq!(types[0..2], [b"ftyp".as_slice(), b"moov"]);
        assert!(!types.contains(&b"sidx".as_slice()), "sidx 要丢掉");
        let moov = kids(&top[1]).unwrap();
        assert_eq!(moov.iter().filter(|b| &b.typ == b"trak").count(), 2);
        // 第二条轨道 track_ID = 2，mvex 两个 trex
        let traks: Vec<_> = moov.iter().filter(|b| &b.typ == b"trak").collect();
        let tk = |t: &Bx| u32::from_be_bytes(find(&kids(t).unwrap(), b"tkhd").unwrap().raw[20..24].try_into().unwrap());
        assert_eq!((tk(traks[0]), tk(traks[1])), (1, 2));
        assert_eq!(kids(find(&moov, b"mvex").unwrap()).unwrap().len(), 2);
        // 5 个片段按时间交错，序号 1..5 连续，声音片段的 tfhd 改成 2
        let moofs: Vec<_> = top.iter().filter(|b| &b.typ == b"moof").collect();
        assert_eq!(moofs.len(), 5);
        let seqs: Vec<u32> = moofs.iter().map(|m| u32::from_be_bytes(m.raw[20..24].try_into().unwrap())).collect();
        assert_eq!(seqs, vec![1, 2, 3, 4, 5]);
        let ids: Vec<u32> = moofs.iter().map(|m| {
            let traf = find(&kids(m).unwrap(), b"traf").unwrap().raw.to_vec();
            u32::from_be_bytes(traf[8 + 12..8 + 16].try_into().unwrap())
        }).collect();
        assert_eq!(ids.iter().filter(|&&x| x == 2).count(), 3);
        assert_eq!(top.iter().filter(|b| &b.typ == b"mdat").count(), 5);
    }

    /// 真实文件：MERGE_V / MERGE_A / MERGE_OUT 三个环境变量，cargo test real_files -- --ignored
    #[test]
    #[ignore]
    fn real_files() {
        let (v, a, o) = (std::env::var("MERGE_V").unwrap(), std::env::var("MERGE_A").unwrap(), std::env::var("MERGE_OUT").unwrap());
        let out = merge(&std::fs::read(v).unwrap(), &std::fs::read(a).unwrap()).unwrap();
        std::fs::write(o, out).unwrap();
    }

    #[test]
    fn rejects_absolute_offsets() {
        let mut v = fmp4(90000, &[0]);
        // 把 tfhd 的 flags 改成带 base-data-offset
        let at = v.windows(4).position(|w| w == b"tfhd").unwrap() + 5;
        v[at..at + 3].copy_from_slice(&[0, 0, 1]);
        assert!(merge(&v, &fmp4(48000, &[0])).unwrap_err().contains("绝对偏移"));
    }
}
