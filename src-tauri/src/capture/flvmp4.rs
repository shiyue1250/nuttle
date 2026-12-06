//! 直播录像：把拉流里的 FLV（H.264 + AAC）边收边转成分片 MP4（fMP4），不用 ffmpeg，只换封装不重新编码。
//! FLV 的 AVC 包本身就是 MP4 的样本格式（长度前缀的 NALU），AVC 配置就是 avcC、AAC 配置就是 esds 里的 AudioSpecificConfig，
//! 所以只要写：开头 ftyp + moov（两条轨道、没有样本表），之后每 2 秒左右（遇到关键帧）一个 moof + mdat。
//! 中途断了（囤囤鼠退出、断网）已经写下的片段照样能播。时间单位两条轨道都用毫秒（FLV 时间戳就是毫秒）。
//! 画面认 H.264（FLV 编码号 7，写 avc1 / avcC）和 H.265（12，视频号直播实测是它，写 hvc1 / hvcC：苹果系播放器只认 hvc1）；
//! 别的编码不录画面，录音照常。宽高：H.264 从 SPS 读，读不出、或是 H.265，用流开头 onMetaData 里的 width / height。

use std::io::Write;

/// 一个样本：解码时间（毫秒，从这一段开头算）、数据、是否关键帧、显示时间偏移（毫秒）
struct Sample {
    dts: u32,
    data: Vec<u8>,
    key: bool,
    cts: i32,
}

pub struct Mp4 {
    file: std::fs::File,
    /// 画面配置（avcC / hvcC 的内容）与编码（7 = H.264，12 = H.265）
    avcc: Option<Vec<u8>>,
    codec: u8,
    asc: Option<Vec<u8>>,
    size: (u16, u16),
    started: bool,
    /// 第一个时间戳：之后都减掉它
    t0: Option<u32>,
    video: Vec<Sample>,
    audio: Vec<Sample>,
    seq: u32,
    /// 画面不是 H.264：不录了
    off: bool,
}

/// 2 秒以上、遇到关键帧就出一片
const FRAG_MS: u32 = 2000;

impl Mp4 {
    pub fn new(file: std::fs::File) -> Self {
        Mp4 { file, avcc: None, codec: 7, asc: None, size: (0, 0), started: false, t0: None, video: vec![], audio: vec![], seq: 0, off: false }
    }


    /// 一个 FLV tag：类型（8 音频 / 9 画面）、时间戳（毫秒）、数据
    pub fn tag(&mut self, kind: u8, ts: u32, d: &[u8]) -> std::io::Result<()> {
        if kind == 18 && self.started {
            return Ok(());
        }
        if self.off {
            return Ok(());
        }
        match kind {
            18 => {
                // onMetaData：AMF 里 "width" / "height" 后面跟 0（数字）+ 8 字节浮点
                let num = |k: &[u8]| {
                    let i = d.windows(k.len() + 1).position(|w| &w[..k.len()] == k && w[k.len()] == 0)? + k.len() + 1;
                    Some(f64::from_be_bytes(d.get(i..i + 8)?.try_into().ok()?) as u16)
                };
                if let (Some(w), Some(h)) = (num(b"width"), num(b"height")) {
                    if self.size == (0, 0) {
                        self.size = (w, h);
                    }
                }
            }
            9 if d.len() > 5 => {
                let codec = d[0] & 0x0F;
                if codec != 7 && codec != 12 {
                    self.off = true;
                    return Ok(());
                }
                if d[1] == 0 {
                    if self.avcc.is_none() {
                        if codec == 7 {
                            if let Some(wh) = sps_size(&d[5..]) {
                                self.size = wh;
                            }
                        }
                        self.codec = codec;
                        self.avcc = Some(d[5..].to_vec());
                    }
                    return Ok(());
                }
                if d[1] != 1 || self.avcc.is_none() {
                    return Ok(());
                }
                let key = d[0] >> 4 == 1;
                // 没开头前，从第一个关键帧开始
                if !self.started && !key {
                    return Ok(());
                }
                let cts = (((d[2] as i32) << 16 | (d[3] as i32) << 8 | d[4] as i32) << 8) >> 8;
                let dts = self.rel(ts);
                // 每一片从关键帧开始（拖动时从这里解得出画面）
                if key && self.video.first().is_some_and(|s| dts.saturating_sub(s.dts) >= FRAG_MS) {
                    self.flush(Some(dts))?;
                }
                self.begin()?;
                self.video.push(Sample { dts, data: d[5..].to_vec(), key, cts });
            }
            8 if d.len() > 2 && d[0] >> 4 == 10 => {
                if d[1] == 0 {
                    self.asc.get_or_insert_with(|| d[2..].to_vec());
                    return Ok(());
                }
                if !self.started {
                    return Ok(());
                }
                let dts = self.rel(ts);
                self.audio.push(Sample { dts, data: d[2..].to_vec(), key: true, cts: 0 });
            }
            _ => {}
        }
        Ok(())
    }

    /// 收尾：剩下的样本都写出去
    pub fn finish(&mut self) -> std::io::Result<()> {
        if self.started {
            self.flush(None)?;
        }
        Ok(())
    }

    fn rel(&mut self, ts: u32) -> u32 {
        ts.wrapping_sub(*self.t0.get_or_insert(ts))
    }

    /// 画面和声音配置都齐了：写文件头
    fn begin(&mut self) -> std::io::Result<()> {
        if self.started {
            return Ok(());
        }
        let (Some(avcc), Some(asc)) = (&self.avcc, &self.asc) else { return Ok(()) };
        let head = [bx(b"ftyp", &[b"isom".as_slice(), &512u32.to_be_bytes(), b"isomiso6mp41"].concat()), moov(self.codec, avcc, asc, self.size)].concat();
        self.file.write_all(&head)?;
        self.started = true;
        Ok(())
    }

    /// 写一片。nv：下一片第一帧画面的时间（这一片最后一帧画面的时长靠它算；收尾时没有，照前一帧的时长）
    fn flush(&mut self, nv: Option<u32>) -> std::io::Result<()> {
        let (v, a) = (std::mem::take(&mut self.video), std::mem::take(&mut self.audio));
        let na = None;
        if v.is_empty() && a.is_empty() {
            return Ok(());
        }
        self.seq += 1;
        // 先按 0 偏移拼一次量出 moof 长度，再填真的偏移
        let build = |off: u32| -> Vec<u8> {
            let mut trafs = vec![];
            let mut at = off;
            for (id, q, n) in [(1u32, &v, nv), (2, &a, na)] {
                if q.is_empty() {
                    continue;
                }
                trafs.push(traf(id, q, n, at));
                at += q.iter().map(|s| s.data.len() as u32).sum::<u32>();
            }
            bx(b"moof", &[bx(b"mfhd", &[0u32.to_be_bytes(), self.seq.to_be_bytes()].concat()), trafs.concat()].concat())
        };
        let len = build(0).len() as u32;
        let moof = build(len + 8);
        let body: Vec<u8> = v.iter().chain(a.iter()).flat_map(|s| s.data.iter().copied()).collect();
        self.file.write_all(&moof)?;
        self.file.write_all(&((body.len() + 8) as u32).to_be_bytes())?;
        self.file.write_all(b"mdat")?;
        self.file.write_all(&body)
    }
}

fn bx(typ: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [((body.len() + 8) as u32).to_be_bytes().as_slice(), typ, body].concat()
}

/// 带版本和标志的盒子
fn full(typ: &[u8; 4], ver: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    bx(typ, &[&[ver], &flags.to_be_bytes()[1..], body].concat())
}

const MATRIX: [u32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x40000000];

fn moov(codec: u8, avcc: &[u8], asc: &[u8], (w, h): (u16, u16)) -> Vec<u8> {
    let be = |xs: &[u32]| xs.iter().flat_map(|x| x.to_be_bytes()).collect::<Vec<u8>>();
    let mvhd = full(b"mvhd", 0, 0, &[be(&[0, 0, 1000, 0, 0x10000]), vec![1, 0, 0, 0], vec![0; 8], be(&MATRIX), vec![0; 24], be(&[3])].concat());
    let tkhd = |id: u32, vol: u16, w: u16, h: u16| {
        full(b"tkhd", 0, 3, &[be(&[0, 0, id, 0, 0, 0, 0]), vec![0, 0, 0, 0], vol.to_be_bytes().to_vec(), vec![0, 0], be(&MATRIX), be(&[(w as u32) << 16, (h as u32) << 16])].concat())
    };
    // mdhd：毫秒、语言 und
    let mdhd = full(b"mdhd", 0, 0, &[be(&[0, 0, 1000, 0]), vec![0x55, 0xC4, 0, 0]].concat());
    let hdlr = |t: &[u8; 4], name: &[u8]| full(b"hdlr", 0, 0, &[&[0u8; 4], t.as_slice(), &[0u8; 12], name, &[0]].concat());
    let dinf = bx(b"dinf", &full(b"dref", 0, 0, &[be(&[1]), full(b"url ", 0, 1, &[])].concat()));
    let empty = [full(b"stts", 0, 0, &be(&[0])), full(b"stsc", 0, 0, &be(&[0])), full(b"stsz", 0, 0, &be(&[0, 0])), full(b"stco", 0, 0, &be(&[0]))].concat();
    let (entry, cfg) = if codec == 12 { (b"hvc1", b"hvcC") } else { (b"avc1", b"avcC") };
    let avc1 = bx(
        entry,
        &[vec![0; 6], vec![0, 1], vec![0; 16], w.to_be_bytes().to_vec(), h.to_be_bytes().to_vec(), be(&[0x480000, 0x480000, 0]), vec![0, 1], vec![0; 32], vec![0, 0x18, 0xFF, 0xFF], bx(cfg, avcc)].concat(),
    );
    // AAC 采样率、声道从 AudioSpecificConfig 读
    let sr_idx = asc.get(..2).map_or(4, |a| ((a[0] & 7) << 1) | (a[1] >> 7));
    let rate = [96000u32, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350].get(sr_idx as usize).copied().unwrap_or(44100);
    let ch = asc.get(1).map_or(2, |b| ((b >> 3) & 0xF) as u16);
    let dsi = [&[0x05, asc.len() as u8], asc].concat();
    let dcd = [&[0x04, (13 + dsi.len()) as u8, 0x40, 0x15, 0, 0, 0], be(&[0, 0]).as_slice(), &dsi].concat();
    let esd = [&[0x03, (3 + dcd.len() + 3) as u8, 0, 2, 0], dcd.as_slice(), &[0x06, 1, 2]].concat();
    let mp4a = bx(b"mp4a", &[vec![0; 6], vec![0, 1], vec![0; 8], ch.to_be_bytes().to_vec(), vec![0, 16, 0, 0, 0, 0], (rate.min(65535) << 16).to_be_bytes().to_vec(), full(b"esds", 0, 0, &esd)].concat());
    let trak = |id: u32, tk: Vec<u8>, t: &[u8; 4], name: &[u8], mh: Vec<u8>, entry: Vec<u8>| {
        let stbl = bx(b"stbl", &[full(b"stsd", 0, 0, &[be(&[1]), entry].concat()), empty.clone()].concat());
        let minf = bx(b"minf", &[mh, dinf.clone(), stbl].concat());
        let _ = id;
        bx(b"trak", &[tk, bx(b"mdia", &[mdhd.clone(), hdlr(t, name), minf].concat())].concat())
    };
    let vt = trak(1, tkhd(1, 0, w, h), b"vide", b"Video", full(b"vmhd", 0, 1, &[0; 8]), avc1);
    let at = trak(2, tkhd(2, 0x0100, 0, 0), b"soun", b"Sound", full(b"smhd", 0, 0, &[0; 4]), mp4a);
    let trex = |id: u32| full(b"trex", 0, 0, &be(&[id, 1, 0, 0, 0]));
    bx(b"moov", &[mvhd, vt, at, bx(b"mvex", &[trex(1), trex(2)].concat())].concat())
}

/// 一条轨道这一片的 traf：tfhd（基准是 moof）+ tfdt + trun（时长、大小、标志、显示偏移）
fn traf(id: u32, q: &[Sample], next: Option<u32>, data_off: u32) -> Vec<u8> {
    let tfhd = full(b"tfhd", 0, 0x020000, &id.to_be_bytes());
    let tfdt = full(b"tfdt", 1, 0, &(q[0].dts as u64).to_be_bytes());
    let mut rows = vec![];
    for (i, s) in q.iter().enumerate() {
        // 最后一个样本：有下一片的第一个就用它，没有（收尾）就照前一个的时长
        let end = q.get(i + 1).map(|n| n.dts).or(next).unwrap_or_else(|| s.dts + if i > 0 { s.dts - q[i - 1].dts } else { 23 });
        let flags: u32 = if s.key { 0x0200_0000 } else { 0x0101_0000 };
        for x in [end.saturating_sub(s.dts), s.data.len() as u32, flags, s.cts as u32] {
            rows.extend_from_slice(&x.to_be_bytes());
        }
    }
    let trun = full(b"trun", 1, 0x000F01, &[(q.len() as u32).to_be_bytes().to_vec(), data_off.to_be_bytes().to_vec(), rows].concat());
    bx(b"traf", &[tfhd, tfdt, trun].concat())
}

/// 从 avcC 里的第一个 SPS 读画面宽高（读不出就是 0，播放器照样按 SPS 解）
fn sps_size(avcc: &[u8]) -> Option<(u16, u16)> {
    if avcc.len() < 8 || avcc[5] & 0x1F == 0 {
        return None;
    }
    let n = u16::from_be_bytes([avcc[6], avcc[7]]) as usize;
    let raw = avcc.get(8..8 + n)?;
    // 去掉防竞争字节 00 00 03
    let mut rbsp = Vec::with_capacity(raw.len());
    for (i, &b) in raw.iter().enumerate().skip(1) {
        if b == 3 && i >= 3 && raw[i - 1] == 0 && raw[i - 2] == 0 {
            continue;
        }
        rbsp.push(b);
    }
    let mut r = Bits { d: &rbsp, at: 0 };
    let profile = r.u(8)?;
    r.u(16)?;
    r.ue()?;
    let mut chroma = 1;
    if [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].contains(&profile) {
        chroma = r.ue()?;
        if chroma == 3 {
            r.u(1)?;
        }
        r.ue()?;
        r.ue()?;
        r.u(1)?;
        if r.u(1)? == 1 {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if r.u(1)? == 1 {
                    let (mut last, mut next) = (8i32, 8i32);
                    for _ in 0..if i < 6 { 16 } else { 64 } {
                        if next != 0 {
                            next = (last + r.se()? + 256) % 256;
                        }
                        last = if next == 0 { last } else { next };
                    }
                }
            }
        }
    }
    r.ue()?;
    match r.ue()? {
        0 => {
            r.ue()?;
        }
        1 => {
            r.u(1)?;
            r.se()?;
            r.se()?;
            for _ in 0..r.ue()? {
                r.se()?;
            }
        }
        _ => {}
    }
    r.ue()?;
    r.u(1)?;
    let w = r.ue()? + 1;
    let h = r.ue()? + 1;
    let frame_only = r.u(1)?;
    if frame_only == 0 {
        r.u(1)?;
    }
    r.u(1)?;
    let (mut cl, mut cr, mut ct, mut cb) = (0, 0, 0, 0);
    if r.u(1)? == 1 {
        (cl, cr, ct, cb) = (r.ue()?, r.ue()?, r.ue()?, r.ue()?);
    }
    let (sx, sy) = match chroma {
        1 => (2, 2 * (2 - frame_only)),
        2 => (2, 2 - frame_only),
        _ => (1, 2 - frame_only),
    };
    let width = w * 16 - (cl + cr) * sx;
    let height = (2 - frame_only) * h * 16 - (ct + cb) * sy;
    Some((u16::try_from(width).ok()?, u16::try_from(height).ok()?))
}

struct Bits<'a> {
    d: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn u(&mut self, n: usize) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            let b = self.d.get(self.at / 8)? >> (7 - self.at % 8) & 1;
            v = v << 1 | b as u32;
            self.at += 1;
        }
        Some(v)
    }
    fn ue(&mut self) -> Option<u32> {
        let mut z = 0;
        while self.u(1)? == 0 {
            z += 1;
            if z > 31 {
                return None;
            }
        }
        Some((1u32 << z) - 1 + self.u(z)?)
    }
    fn se(&mut self) -> Option<i32> {
        let k = self.ue()? as i64;
        Some(if k % 2 == 1 { (k + 1) / 2 } else { -(k / 2) } as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一个真实的 1280×720 High profile SPS（x264 默认）读得出宽高
    #[test]
    fn sps_width_height() {
        let sps = [0x67, 0x64, 0x00, 0x1F, 0xAC, 0xD9, 0x40, 0x50, 0x05, 0xBB, 0x01, 0x10, 0x00, 0x00, 0x03, 0x00, 0x10, 0x00, 0x00, 0x03, 0x03, 0xC0, 0xF1, 0x83, 0x19, 0x60];
        let avcc = [&[1, 0x64, 0, 0x1F, 0xFF, 0xE1, 0, sps.len() as u8][..], &sps].concat();
        assert_eq!(sps_size(&avcc), Some((1280, 720)));
    }
}
