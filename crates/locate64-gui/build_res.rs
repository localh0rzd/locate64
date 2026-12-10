//! A Windows `.res` file holding an icon, written by hand so embedding it
//! needs no resource compiler (`rc.exe`) and no extra crate: the MSVC linker
//! takes a `.res` file as an input like an object file.
//!
//! Included by `build.rs` and by `tests/app_icon.rs`.

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
/// The lowest group id: Explorer shows the first icon group as the `.exe`'s.
const GROUP_ID: u16 = 1;
const MEMORY_FLAGS: u16 = 0x1030; // MOVEABLE | PURE | DISCARDABLE
const LANG_EN_US: u16 = 0x0409;

/// One resource entry: header (type and name as numeric ids) and data, both
/// padded to a multiple of 4 bytes.
fn entry(out: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes()); // header size
    for id in [kind, name] {
        out.extend(0xFFFFu16.to_le_bytes());
        out.extend(id.to_le_bytes());
    }
    out.extend(0u32.to_le_bytes()); // data version
    out.extend(MEMORY_FLAGS.to_le_bytes());
    out.extend(LANG_EN_US.to_le_bytes());
    out.extend(0u32.to_le_bytes()); // version
    out.extend(0u32.to_le_bytes()); // characteristics
    out.extend(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

/// The `.res` bytes for the images of an `.ico` file: one `RT_ICON` per image
/// and an `RT_GROUP_ICON` that lists them.
pub fn icon_resource(ico: &[u8]) -> Vec<u8> {
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    let mut out = Vec::new();
    // the empty first entry every .res file starts with
    out.extend([0, 0, 0, 0, 32, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0]);
    out.extend([0u8; 16]);
    let mut group = Vec::new();
    group.extend([0, 0, 1, 0]); // reserved, type 1 (icon)
    group.extend((count as u16).to_le_bytes());
    for i in 0..count {
        let dir = &ico[6 + 16 * i..6 + 16 * (i + 1)];
        let size = u32::from_le_bytes(dir[8..12].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(dir[12..16].try_into().unwrap()) as usize;
        let id = i as u16 + 1;
        entry(&mut out, RT_ICON, id, &ico[offset..offset + size]);
        group.extend(&dir[..12]); // width, height, colours, reserved, planes, bit count, size
        group.extend(id.to_le_bytes());
    }
    entry(&mut out, RT_GROUP_ICON, GROUP_ID, &group);
    out
}
