use anyhow::{bail, Context, Result};
#[cfg(test)]
use std::io::{Cursor, Write};

const MAX_HUFFMAN_BITS: usize = 15;

/// Compute IEEE 802.3 CRC-32 checksum.
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

/// Compute RFC 1950 Adler-32 checksum.
pub(crate) fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let mut s1 = 1u32;
    let mut s2 = 0u32;
    for &byte in data {
        s1 = (s1 + u32::from(byte)) % MOD;
        s2 = (s2 + s1) % MOD;
    }
    (s2 << 16) | s1
}

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_buf: u64,
    bit_count: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_buf: 0,
            bit_count: 0,
        }
    }

    fn ensure(&mut self, n: u8) -> Result<()> {
        while self.bit_count < n {
            if self.byte_pos >= self.data.len() {
                bail!("DEFLATE 数据流意外截断");
            }
            self.bit_buf |= u64::from(self.data[self.byte_pos]) << self.bit_count;
            self.byte_pos += 1;
            self.bit_count += 8;
        }
        Ok(())
    }

    fn read_bits(&mut self, n: u8) -> Result<u32> {
        if n == 0 {
            return Ok(0);
        }
        self.ensure(n)?;
        let val = (self.bit_buf & ((1u64 << n) - 1)) as u32;
        self.bit_buf >>= n;
        self.bit_count -= n;
        Ok(val)
    }

    fn align_byte(&mut self) {
        let drop = self.bit_count % 8;
        if drop > 0 {
            self.bit_buf >>= drop;
            self.bit_count -= drop;
        }
    }

    fn read_aligned_bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        self.align_byte();
        let buffered_bytes = usize::from(self.bit_count / 8);
        self.byte_pos -= buffered_bytes;
        self.bit_buf = 0;
        self.bit_count = 0;
        if self.byte_pos + len > self.data.len() {
            bail!("DEFLATE 非压缩块长度越界");
        }
        let slice = &self.data[self.byte_pos..self.byte_pos + len];
        self.byte_pos += len;
        Ok(slice)
    }
}

struct HuffmanTree {
    counts: [u16; MAX_HUFFMAN_BITS + 1],
    symbols: Vec<u16>,
}

impl HuffmanTree {
    fn from_lengths(lengths: &[u8]) -> Result<Self> {
        let mut counts = [0u16; MAX_HUFFMAN_BITS + 1];
        for &len in lengths {
            if usize::from(len) > MAX_HUFFMAN_BITS {
                bail!("Huffman 编码长度超出限制");
            }
            if len > 0 {
                counts[usize::from(len)] += 1;
            }
        }
        let mut offsets = [0u16; MAX_HUFFMAN_BITS + 1];
        let mut total = 0u16;
        for bits in 1..=MAX_HUFFMAN_BITS {
            offsets[bits] = total;
            total += counts[bits];
        }
        let mut symbols = vec![0u16; usize::from(total)];
        for (sym, &len) in lengths.iter().enumerate() {
            if len > 0 {
                let idx = usize::from(offsets[usize::from(len)]);
                offsets[usize::from(len)] += 1;
                symbols[idx] = sym as u16;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for len in 1..=MAX_HUFFMAN_BITS {
            code |= reader.read_bits(1)? as i32;
            let count = i32::from(self.counts[len]);
            if code - count < first {
                return Ok(self.symbols[(index + (code - first)) as usize]);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        bail!("无效的 Huffman 编码")
    }
}

fn fixed_trees() -> Result<(HuffmanTree, HuffmanTree)> {
    let mut lit_lengths = [0u8; 288];
    lit_lengths[0..=143].fill(8);
    lit_lengths[144..=255].fill(9);
    lit_lengths[256..=279].fill(7);
    lit_lengths[280..=287].fill(8);
    let dist_lengths = [5u8; 32];
    Ok((
        HuffmanTree::from_lengths(&lit_lengths)?,
        HuffmanTree::from_lengths(&dist_lengths)?,
    ))
}

fn dynamic_trees(reader: &mut BitReader<'_>) -> Result<(HuffmanTree, HuffmanTree)> {
    const ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let hlit = reader.read_bits(5)? as usize + 257;
    let hdist = reader.read_bits(5)? as usize + 1;
    let hclen = reader.read_bits(4)? as usize + 4;
    if hlit > 286 || hdist > 30 {
        bail!("动态 Huffman 表头超限");
    }
    let mut cl_lengths = [0u8; 19];
    for i in 0..hclen {
        cl_lengths[ORDER[i]] = reader.read_bits(3)? as u8;
    }
    let cl_tree = HuffmanTree::from_lengths(&cl_lengths)?;
    let total = hlit + hdist;
    let mut lengths = Vec::with_capacity(total);
    while lengths.len() < total {
        let sym = cl_tree.decode(reader)?;
        match sym {
            0..=15 => lengths.push(sym as u8),
            16 => {
                let prev = *lengths.last().context("动态 Huffman 重复长度缺少前驱")?;
                let rep = reader.read_bits(2)? as usize + 3;
                if lengths.len() + rep > total {
                    bail!("动态 Huffman 长度表溢出");
                }
                lengths.resize(lengths.len() + rep, prev);
            }
            17 => {
                let rep = reader.read_bits(3)? as usize + 3;
                if lengths.len() + rep > total {
                    bail!("动态 Huffman 零长度表溢出");
                }
                lengths.resize(lengths.len() + rep, 0);
            }
            18 => {
                let rep = reader.read_bits(7)? as usize + 11;
                if lengths.len() + rep > total {
                    bail!("动态 Huffman 长零长度表溢出");
                }
                lengths.resize(lengths.len() + rep, 0);
            }
            _ => bail!("未知动态 Huffman 符号：{sym}"),
        }
    }
    Ok((
        HuffmanTree::from_lengths(&lengths[..hlit])?,
        HuffmanTree::from_lengths(&lengths[hlit..])?,
    ))
}

/// Decompress raw RFC 1951 DEFLATE stream with a hard output size bound.
pub(crate) fn inflate_raw_bounded(input: &[u8], max_out: usize) -> Result<Vec<u8>> {
    const LEN_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u8; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];

    let mut reader = BitReader::new(input);
    let mut out = Vec::new();
    loop {
        let bfinal = reader.read_bits(1)?;
        let btype = reader.read_bits(2)?;
        match btype {
            0 => {
                let header = reader.read_aligned_bytes(4)?;
                let len = u16::from_le_bytes([header[0], header[1]]);
                let nlen = u16::from_le_bytes([header[2], header[3]]);
                if len != !nlen {
                    bail!("DEFLATE 非压缩块校验失败");
                }
                if out.len() + usize::from(len) > max_out {
                    bail!("解压结果超过 {} 字节安全上限", max_out);
                }
                let raw = reader.read_aligned_bytes(usize::from(len))?;
                out.extend_from_slice(raw);
            }
            1 | 2 => {
                let (lit_tree, dist_tree) = if btype == 1 {
                    fixed_trees()?
                } else {
                    dynamic_trees(&mut reader)?
                };
                loop {
                    let sym = lit_tree.decode(&mut reader)?;
                    match sym {
                        0..=255 => {
                            if out.len() >= max_out {
                                bail!("解压结果超过 {} 字节安全上限", max_out);
                            }
                            out.push(sym as u8);
                        }
                        256 => break,
                        257..=285 => {
                            let idx = usize::from(sym - 257);
                            let length = usize::from(LEN_BASE[idx])
                                + reader.read_bits(LEN_EXTRA[idx])? as usize;
                            let d_sym = usize::from(dist_tree.decode(&mut reader)?);
                            if d_sym >= 30 {
                                bail!("DEFLATE 距离符号越界");
                            }
                            let distance = usize::from(DIST_BASE[d_sym])
                                + reader.read_bits(DIST_EXTRA[d_sym])? as usize;
                            if distance == 0 || distance > out.len() {
                                bail!("DEFLATE 回溯距离越界");
                            }
                            if out.len() + length > max_out {
                                bail!("解压结果超过 {} 字节安全上限", max_out);
                            }
                            for _ in 0..length {
                                let b = out[out.len() - distance];
                                out.push(b);
                            }
                        }
                        _ => bail!("DEFLATE 无效符号：{sym}"),
                    }
                }
            }
            _ => bail!("DEFLATE 不支持的块类型：{btype}"),
        }
        if bfinal == 1 {
            break;
        }
    }
    Ok(out)
}

/// Decompress RFC 1952 GZip bytes with a hard output size bound.
pub(crate) fn gunzip_bounded(bytes: &[u8], max_out: usize) -> Result<Vec<u8>> {
    if bytes.len() < 18 || bytes[0] != 0x1f || bytes[1] != 0x8b || bytes[2] != 8 {
        bail!("不是有效的 GZip 压缩流");
    }
    let flg = bytes[3];
    let mut pos = 10usize;
    if flg & 0x04 != 0 {
        if pos + 2 > bytes.len() {
            bail!("GZip FEXTRA 头截断");
        }
        let xlen = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        pos += 2 + xlen;
    }
    if flg & 0x08 != 0 {
        while pos < bytes.len() && bytes[pos] != 0 {
            pos += 1;
        }
        pos += 1;
    }
    if flg & 0x10 != 0 {
        while pos < bytes.len() && bytes[pos] != 0 {
            pos += 1;
        }
        pos += 1;
    }
    if flg & 0x02 != 0 {
        pos += 2;
    }
    if pos + 8 > bytes.len() {
        bail!("GZip 数据流截断");
    }
    let payload = &bytes[pos..bytes.len() - 8];
    let out = inflate_raw_bounded(payload, max_out)?;
    let trailer = &bytes[bytes.len() - 8..];
    let expected_crc = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
    let expected_isize = u32::from_le_bytes([trailer[4], trailer[5], trailer[6], trailer[7]]);
    if crc32(&out) != expected_crc {
        bail!("GZip CRC-32 校验失败");
    }
    if (out.len() as u32) != expected_isize {
        bail!("GZip 长度校验失败");
    }
    Ok(out)
}

/// Decompress RFC 1950 Zlib bytes with a hard output size bound.
pub(crate) fn zlib_decompress_bounded(bytes: &[u8], max_out: usize) -> Result<Vec<u8>> {
    if bytes.len() < 6 {
        bail!("不是有效的 Zlib 压缩流");
    }
    let cmf = bytes[0];
    let flg = bytes[1];
    if (cmf & 0x0f) != 8 || ((u16::from(cmf) * 256 + u16::from(flg)) % 31) != 0 {
        bail!("Zlib 头校验失败");
    }
    let mut pos = 2usize;
    if flg & 0x20 != 0 {
        pos += 4;
    }
    if pos + 4 > bytes.len() {
        bail!("Zlib 数据流截断");
    }
    let payload = &bytes[pos..bytes.len() - 4];
    let out = inflate_raw_bounded(payload, max_out)?;
    let trailer = &bytes[bytes.len() - 4..];
    let expected_adler = u32::from_be_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
    if adler32(&out) != expected_adler {
        bail!("Zlib Adler-32 校验失败");
    }
    Ok(out)
}

/// Compress bytes into RFC 1952 GZip format reusing the locked `zip` crate's DEFLATE engine.
#[cfg(test)]
pub(crate) fn gzip_compress(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        writer.start_file("a", options)?;
        writer.write_all(bytes)?;
        writer.finish()?;
    }
    let zip_bytes = cursor.into_inner();
    if zip_bytes.len() < 31 || &zip_bytes[0..4] != b"PK\x03\x04" {
        bail!("生成压缩流失败");
    }
    let fname_len = u16::from_le_bytes([zip_bytes[26], zip_bytes[27]]) as usize;
    let extra_len = u16::from_le_bytes([zip_bytes[28], zip_bytes[29]]) as usize;
    let comp_len =
        u32::from_le_bytes([zip_bytes[18], zip_bytes[19], zip_bytes[20], zip_bytes[21]]) as usize;
    let data_start = 30 + fname_len + extra_len;
    let data_end = data_start + comp_len;
    if data_end > zip_bytes.len() {
        bail!("压缩流结构异常");
    }
    let mut gz = Vec::with_capacity(10 + comp_len + 8);
    gz.extend_from_slice(&[0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0x03]);
    gz.extend_from_slice(&zip_bytes[data_start..data_end]);
    gz.extend_from_slice(&crc32(bytes).to_le_bytes());
    gz.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    Ok(gz)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gzip_roundtrip_and_checksum_validation() {
        let sample = b"Hello Minecraft! ".repeat(200);
        let compressed = gzip_compress(&sample).unwrap();
        let restored = gunzip_bounded(&compressed, 1024 * 1024).unwrap();
        assert_eq!(restored, sample);

        let mut corrupted = compressed.clone();
        let last = corrupted.len() - 1;
        corrupted[last] ^= 0xff;
        assert!(gunzip_bounded(&corrupted, 1024 * 1024).is_err());

        assert!(gunzip_bounded(&compressed, 100).is_err());
    }

    #[test]
    fn zlib_decompresses_known_vector() {
        // Zlib-compressed "hello"
        let zlib_hello = [
            0x78, 0x9c, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0x00, 0x06, 0x2c, 0x02, 0x15,
        ];
        assert_eq!(
            zlib_decompress_bounded(&zlib_hello, 1024).unwrap(),
            b"hello"
        );
    }
}
