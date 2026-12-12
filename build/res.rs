//! The resource file `build.rs` embeds in Folio.exe: the icon in every size
//! the `.ico` holds, and the version block Explorer shows under Properties.
//!
//! Written here instead of with a resource compiler, so the build needs
//! nothing but Cargo and a linker. Tested by `tests/resources.rs`.

/// Everything in the file comes from these.
pub struct Input<'a> {
    /// The bytes of `assets/icon.ico`.
    pub icon: &'a [u8],
    /// The crate version, for example `2.0.0`.
    pub version: &'a str,
    /// A debug build says so in its version block.
    pub debug: bool,
}

/// Build the whole resource file.
pub fn resource_file(input: &Input<'_>) -> Result<Vec<u8>, String> {
    let images = icon_images(input.icon)?;
    let mut out = Vec::new();
    // The file opens with one empty record, as the resource compiler's files
    // do; the linker reads it as the start marker.
    header(&mut out, 0, 0, 0, 0);
    for (index, image) in images.iter().enumerate() {
        // Icon ids start at 1; the group refers to them by these numbers.
        let id = u16::try_from(index + 1).map_err(|_| "too many images in the icon".to_string())?;
        push(&mut out, Kind::Icon, id, &image.bytes);
    }
    push(&mut out, Kind::GroupIcon, 1, &icon_group(&images));
    push(
        &mut out,
        Kind::Version,
        1,
        &version_info(input.version, input.debug),
    );
    pad(&mut out);
    Ok(out)
}

fn u16_at(bytes: &[u8], at: usize) -> Result<usize, String> {
    let end = at.checked_add(2).ok_or("overflow")?;
    let pair = bytes.get(at..end).ok_or("the icon file is cut short")?;
    Ok(u16::from_le_bytes([pair[0], pair[1]]) as usize)
}

fn u32_at(bytes: &[u8], at: usize) -> Result<usize, String> {
    let end = at.checked_add(4).ok_or("overflow")?;
    let quad = bytes.get(at..end).ok_or("the icon file is cut short")?;
    Ok(u32::from_le_bytes([quad[0], quad[1], quad[2], quad[3]]) as usize)
}

/// One image of an icon file.
struct IconImage {
    /// The 12 bytes an `ICONDIRENTRY` shares with a `GRPICONDIRENTRY`:
    /// width, height, colours, reserved, planes, bits, size.
    entry: [u8; 12],
    bytes: Vec<u8>,
}

fn icon_images(ico: &[u8]) -> Result<Vec<IconImage>, String> {
    if ico.len() < 6 || u16_at(ico, 0)? != 0 {
        return Err("not an icon file".into());
    }
    if u16_at(ico, 2)? != 1 {
        return Err("the icon file does not hold icons".into());
    }
    let count = u16_at(ico, 4)?;
    if count == 0 {
        return Err("the icon file holds no images".into());
    }
    let mut images = Vec::with_capacity(count);
    for index in 0..count {
        let at = 6 + 16 * index;
        let entry: [u8; 12] = ico
            .get(at..at + 12)
            .ok_or("the icon file is cut short")?
            .try_into()
            .expect("12 bytes asked, 12 bytes given");
        // After the first 12 bytes of the entry come the image's size and its position.
        let size = u32_at(ico, at + 8)?;
        let offset = u32_at(ico, at + 12)?;
        let end = offset.checked_add(size).ok_or("overflow")?;
        let bytes = ico
            .get(offset..end)
            .ok_or("an image of the icon is cut short")?;
        if size == 0 {
            return Err("an image of the icon is empty".into());
        }
        images.push(IconImage {
            entry,
            bytes: bytes.to_vec(),
        });
    }
    Ok(images)
}

/// `RT_GROUP_ICON`: the directory Explorer and the taskbar read to pick a size.
fn icon_group(images: &[IconImage]) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + 14 * images.len());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(images.len() as u16).to_le_bytes());
    for (index, image) in images.iter().enumerate() {
        out.extend_from_slice(&image.entry);
        out.extend_from_slice(&((index + 1) as u16).to_le_bytes());
    }
    out
}

/// `RT_VERSION`: a `VS_VERSIONINFO` tree.
fn version_info(version: &str, debug: bool) -> Vec<u8> {
    let [major, minor, build, _] = version_numbers(version);
    let high = (u32::from(major) << 16) | u32::from(minor);
    let low = u32::from(build) << 16;
    // VS_FIXEDFILEINFO: thirteen numbers, 52 bytes.
    let fixed: [u32; 13] = [
        0xFEEF_04BD,      // signature
        0x0001_0000,      // structure version
        high,             // file version, major and minor
        low,              // file version, build
        high,             // product version, major and minor
        low,              // product version, build
        0x0000_003F,      // which flags are valid
        u32::from(debug), // VS_FF_DEBUG
        0x0004_0004,      // VOS_NT_WINDOWS32
        0x0000_0001,      // VFT_APP
        0,                // file subtype
        0,                // file date
        0,
    ];
    let fixed: Vec<u8> = fixed.into_iter().flat_map(u32::to_le_bytes).collect();

    let strings = [
        ("CompanyName", "iK4w4"),
        ("FileDescription", "Folio"),
        ("FileVersion", version),
        ("InternalName", "Folio"),
        ("OriginalFilename", "Folio.exe"),
        ("ProductName", "Folio"),
        ("ProductVersion", version),
    ]
    .into_iter()
    .map(|(key, value)| block(key, Value::Text(value), &[]))
    .collect::<Vec<_>>();
    // The string table is named by its language and code page: neutral and
    // Unicode, as the 1.1.0 exe has it.
    let table = block("000004b0", Value::None, &strings);
    let string_info = block("StringFileInfo", Value::None, &[table]);
    let translation = [0u16, 1200u16]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<u8>>();
    let var = block("Translation", Value::Bytes(&translation), &[]);
    let var_info = block("VarFileInfo", Value::None, &[var]);
    block(
        "VS_VERSION_INFO",
        Value::Bytes(&fixed),
        &[string_info, var_info],
    )
}

/// The four numbers of a version: `2.1.3-rc.1` is `2, 1, 3, 0`.
fn version_numbers(version: &str) -> [u16; 4] {
    let plain = version.split(['-', '+']).next().unwrap_or(version);
    let mut numbers = [0u16; 4];
    for (slot, part) in numbers.iter_mut().zip(plain.split('.')) {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        *slot = digits.parse().unwrap_or(0);
    }
    numbers
}

/// What a node of the version tree carries besides its children.
enum Value<'a> {
    None,
    Text(&'a str),
    Bytes(&'a [u8]),
}

/// One node of the version tree. Every node starts on a four-byte boundary,
/// and its length counts the padding at its end.
fn block(key: &str, value: Value<'_>, children: &[Vec<u8>]) -> Vec<u8> {
    let (value_length, value_kind, value) = match value {
        Value::None => (0u16, 1u16, Vec::new()),
        Value::Text(text) => {
            // Text is counted in characters, the closing zero included.
            let units = text.encode_utf16().count() as u16 + 1;
            (
                units,
                1u16,
                text.encode_utf16()
                    .chain([0])
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            )
        }
        Value::Bytes(bytes) => (bytes.len() as u16, 0u16, bytes.to_vec()),
    };
    let mut out = Vec::new();
    out.extend_from_slice(&[0; 2]); // the length, written at the end
    out.extend_from_slice(&value_length.to_le_bytes());
    out.extend_from_slice(&value_kind.to_le_bytes());
    out.extend_from_slice(
        &key.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<u8>>(),
    );
    pad(&mut out);
    out.extend_from_slice(&value);
    pad(&mut out);
    for child in children {
        out.extend_from_slice(child);
    }
    pad(&mut out);
    let length = u16::try_from(out.len()).expect("a version block under 64 KiB");
    out[0..2].copy_from_slice(&length.to_le_bytes());
    out
}

fn pad(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

/// The three resource kinds Folio embeds, by their Windows numbers.
#[derive(Clone, Copy)]
enum Kind {
    Icon,
    GroupIcon,
    Version,
}

impl Kind {
    fn number(self) -> u16 {
        match self {
            Self::Icon => 3,
            Self::GroupIcon => 14,
            Self::Version => 16,
        }
    }

    /// The flags the resource compiler gives each kind.
    fn flags(self) -> u16 {
        match self {
            Self::Icon => 0x1010,      // movable, discardable
            Self::GroupIcon => 0x1030, // movable, pure, discardable
            Self::Version => 0x0030,   // pure
        }
    }
}

/// One record of the file: its header, then its data, then padding.
fn push(out: &mut Vec<u8>, kind: Kind, id: u16, data: &[u8]) {
    header(out, kind.number(), id, kind.flags(), data.len());
    out.extend_from_slice(data);
    pad(out);
}

/// The 32-byte record header: size of the data, size of the header, the kind
/// and the id as ordinals, then the fields Windows ignores.
fn header(out: &mut Vec<u8>, kind: u16, id: u16, flags: u16, data_size: usize) {
    out.extend_from_slice(&(data_size as u32).to_le_bytes());
    out.extend_from_slice(&32u32.to_le_bytes());
    // An ordinal is the marker 0xFFFF followed by the number.
    for word in [0xFFFFu16, kind, 0xFFFF, id] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(&0u32.to_le_bytes()); // data version
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // neutral language
    out.extend_from_slice(&0u32.to_le_bytes()); // version
    out.extend_from_slice(&0u32.to_le_bytes()); // characteristics
}
