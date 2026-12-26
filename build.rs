//! 构建脚本：把 `assets/rustbox.ico` 编成 COFF 资源对象（`.rsrc` 节），通过链接参数嵌入 exe。
//!
//! 为什么手写：本机工具链是 `x86_64-pc-windows-gnu`（rust-lld 链接），没有 Windows SDK 的 `rc.exe`
//! 也没有 MinGW 的 `windres`。这里直接按 PE 资源目录格式生成单节 COFF 对象：
//! - 资源树：`RT_ICON(3)` 下每个尺寸一个 id（1..N）；`RT_GROUP_ICON(14)` 下 id=1 的 `GRPICONDIR`
//!   把各尺寸按宽高/位深列在一起（Windows 按需挑最合适的一档，任务栏 / 资源管理器 / Alt-Tab 都用它）；
//! - 目录项（相对资源节起点的偏移）不需要重定位；`IMAGE_RESOURCE_DATA_ENTRY.OffsetToData`
//!   写的是 RVA，用 32 位 `IMAGE_REL_AMD64_ADDR32NB (0x0003)` 重定位指向 `.rsrc` 节符号，
//!   由链接器填「节 RVA + 节内偏移」。
//!
//! 只对 windows-gnu 生效；其他目标直接跳过（`.ico` 仍可作为其它工具链的资源输入）。

use std::env;
use std::fs;
use std::path::PathBuf;

fn push_u16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn push_u32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn put_u16(v: &mut [u8], off: usize, x: u16) {
    v[off..off + 2].copy_from_slice(&x.to_le_bytes());
}
fn put_u32(v: &mut [u8], off: usize, x: u32) {
    v[off..off + 4].copy_from_slice(&x.to_le_bytes());
}
fn align4(x: usize) -> usize {
    (x + 3) & !3
}

struct IcoImg {
    w: u8,
    h: u8,
    cc: u8,
    rsv: u8,
    bpp: u16,
    blob: Vec<u8>,
}

fn parse_ico(data: &[u8]) -> Option<Vec<IcoImg>> {
    if data.len() < 6 {
        return None;
    }
    let res = u16::from_le_bytes([data[0], data[1]]);
    let typ = u16::from_le_bytes([data[2], data[3]]);
    let n = u16::from_le_bytes([data[4], data[5]]) as usize;
    if res != 0 || typ != 1 || n == 0 || data.len() < 6 + 16 * n {
        return None;
    }
    let mut imgs = Vec::with_capacity(n);
    for i in 0..n {
        let o = 6 + 16 * i;
        let size = u32::from_le_bytes([data[o + 8], data[o + 9], data[o + 10], data[o + 11]]) as usize;
        let off = u32::from_le_bytes([data[o + 12], data[o + 13], data[o + 14], data[o + 15]]) as usize;
        if off.checked_add(size)? > data.len() {
            return None;
        }
        imgs.push(IcoImg {
            w: data[o],
            h: data[o + 1],
            cc: data[o + 2],
            rsv: data[o + 3],
            bpp: u16::from_le_bytes([data[o + 6], data[o + 7]]),
            blob: data[off..off + size].to_vec(),
        });
    }
    Some(imgs)
}

/// 返回（`.rsrc` 节字节, 需要 ADDR32NB 重定位的 32 位字段偏移）。
fn build_rsrc(imgs: &[IcoImg]) -> (Vec<u8>, Vec<usize>) {
    let n = imgs.len();
    // 各层目录偏移（节内相对）
    let dir_l0 = 0usize; // root: 16 + 2*8
    let dir_icon = 16 + 2 * 8;
    let dir_group = dir_icon + 16 + n * 8;
    let l2_names = dir_group + 16 + 8; // RT_ICON 与 RT_GROUP_ICON 的名字目录
    let dir_icon_names = l2_names;
    let dir_group_names = dir_icon_names + (16 + 8) * n;
    let de_icon = dir_group_names + (16 + 8);
    let de_group = de_icon + 16 * n;
    let blob0 = de_group + 16;
    let mut pos = align4(blob0);
    let mut icon_off = Vec::with_capacity(n);
    for im in imgs {
        icon_off.push(pos);
        pos = align4(pos + im.blob.len());
    }
    // GRPICONDIR
    let mut grp = Vec::with_capacity(6 + 14 * n);
    push_u16(&mut grp, 0);
    push_u16(&mut grp, 1);
    push_u16(&mut grp, n as u16);
    for (i, im) in imgs.iter().enumerate() {
        grp.push(im.w);
        grp.push(im.h);
        grp.push(im.cc);
        grp.push(im.rsv);
        push_u16(&mut grp, 1); // planes
        push_u16(&mut grp, im.bpp);
        push_u32(&mut grp, im.blob.len() as u32);
        push_u16(&mut grp, (i + 1) as u16);
    }
    let grp_off = pos;
    let total = grp_off + grp.len();
    let mut buf = vec![0u8; total];
    let mut relocs = Vec::with_capacity(n + 1);

    let dirent = |id: u32, off: usize, is_dir: bool| -> (u32, u32) {
        (id & 0xffff, if is_dir { (off as u32) | 0x8000_0000 } else { off as u32 })
    };
    // root
    put_u16(&mut buf, dir_l0 + 14, 2);
    let (a, b) = dirent(3, dir_icon, true);
    put_u32(&mut buf, dir_l0 + 16, a);
    put_u32(&mut buf, dir_l0 + 20, b);
    let (a, b) = dirent(14, dir_group, true);
    put_u32(&mut buf, dir_l0 + 24, a);
    put_u32(&mut buf, dir_l0 + 28, b);
    // RT_ICON 目录
    put_u16(&mut buf, dir_icon + 14, n as u16);
    for i in 0..n {
        let o = dir_icon + 16 + 8 * i;
        let (a, b) = dirent((i + 1) as u32, dir_icon_names + 24 * i, true);
        put_u32(&mut buf, o, a);
        put_u32(&mut buf, o + 4, b);
        // 名字目录（语言 0x0409）
        let no = dir_icon_names + 24 * i;
        put_u16(&mut buf, no + 14, 1);
        put_u32(&mut buf, no + 16, 0x0409);
        put_u32(&mut buf, no + 20, (de_icon + 16 * i) as u32);
        // 数据项
        put_u32(&mut buf, de_icon + 16 * i, icon_off[i] as u32);
        put_u32(&mut buf, de_icon + 16 * i + 4, imgs[i].blob.len() as u32);
        relocs.push(de_icon + 16 * i);
        buf[icon_off[i]..icon_off[i] + imgs[i].blob.len()].copy_from_slice(&imgs[i].blob);
    }
    // RT_GROUP_ICON 目录
    put_u16(&mut buf, dir_group + 14, 1);
    let (a, b) = dirent(1, dir_group_names, true);
    put_u32(&mut buf, dir_group + 16, a);
    put_u32(&mut buf, dir_group + 20, b);
    put_u16(&mut buf, dir_group_names + 14, 1);
    put_u32(&mut buf, dir_group_names + 16, 0x0409);
    put_u32(&mut buf, dir_group_names + 20, de_group as u32);
    put_u32(&mut buf, de_group, grp_off as u32);
    put_u32(&mut buf, de_group + 4, grp.len() as u32);
    relocs.push(de_group);
    buf[grp_off..grp_off + grp.len()].copy_from_slice(&grp);
    (buf, relocs)
}

/// 单节 COFF 对象（x86_64）：节名 `.rsrc`，带节符号（索引 0）与 ADDR32NB 重定位。
fn build_coff(data: &[u8], relocs: &[usize]) -> Vec<u8> {
    let nrel = relocs.len();
    let raw_off = 20 + 40;
    let rel_off = align4(raw_off + data.len());
    let sym_off = align4(rel_off + 10 * nrel);
    let mut out = Vec::with_capacity(sym_off + 18);
    // 文件头
    push_u16(&mut out, 0x8664); // Machine = AMD64
    push_u16(&mut out, 1); // NumberOfSections
    push_u32(&mut out, 0); // TimeDateStamp
    push_u32(&mut out, sym_off as u32); // PointerToSymbolTable
    push_u32(&mut out, 1); // NumberOfSymbols
    push_u16(&mut out, 0); // SizeOfOptionalHeader
    push_u16(&mut out, 0); // Characteristics
    // 节头
    out.extend_from_slice(b".rsrc\0\0\0");
    push_u32(&mut out, 0); // VirtualSize
    push_u32(&mut out, 0); // VirtualAddress
    push_u32(&mut out, data.len() as u32); // SizeOfRawData
    push_u32(&mut out, raw_off as u32); // PointerToRawData
    push_u32(&mut out, rel_off as u32); // PointerToRelocations
    push_u32(&mut out, 0); // PointerToLinenumbers
    push_u16(&mut out, nrel as u16); // NumberOfRelocations
    push_u16(&mut out, 0); // NumberOfLinenumbers
    push_u32(&mut out, 0x40 | 0x4000_0000 | 0x0030_0000); // CNT_INITIALIZED_DATA | MEM_READ | ALIGN_4BYTES
    out.extend_from_slice(data);
    out.resize(rel_off, 0);
    for &r in relocs {
        push_u32(&mut out, r as u32); // VirtualAddress
        push_u32(&mut out, 0); // SymbolTableIndex = 节符号
        push_u16(&mut out, 0x0003); // IMAGE_REL_AMD64_ADDR32NB
    }
    out.resize(sym_off, 0);
    // 节符号：短名内联、Value=0、SectionNumber=1、Type=0、StorageClass=STATIC(3)、Aux=0
    out.extend_from_slice(b".rsrc\0\0\0");
    push_u32(&mut out, 0);
    push_u16(&mut out, 1);
    push_u16(&mut out, 0);
    out.push(3);
    out.push(0);
    out
}

fn main() {
    println!("cargo:rerun-if-changed=assets/rustbox.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("gnu")
    {
        return;
    }
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let ico = match fs::read(manifest.join("assets/rustbox.ico")) {
        Ok(b) => b,
        Err(_) => return,
    };
    let Some(imgs) = parse_ico(&ico) else {
        println!("cargo:warning=assets/rustbox.ico 解析失败，跳过图标嵌入");
        return;
    };
    let (rsrc, relocs) = build_rsrc(&imgs);
    let obj = build_coff(&rsrc, &relocs);
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("rustbox_rsrc.o");
    if fs::write(&out, &obj).is_ok() {
        println!("cargo:rustc-link-arg={}", out.display());
    }
}
