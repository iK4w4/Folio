#![cfg(windows)]

//! The resource file `build/res.rs` makes is checked by reading it back the
//! way the linker does: record by record, and the version tree node by node.

#[path = "../build/res.rs"]
mod res;

fn build(icon: &[u8], version: &str, debug: bool) -> Vec<u8> {
    res::resource_file(&res::Input {
        icon,
        version,
        debug,
    })
    .expect("a good icon file")
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn utf16(bytes: &[u8]) -> String {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .filter(|pair| **pair != [0, 0])
        .map(|pair| {
            char::from_u32(u16::from_le_bytes([pair[0], pair[1]]) as u32).expect("a character")
        })
        .collect()
}

fn align(number: usize) -> usize {
    (number + 3) & !3
}

/// One record as the linker reads it.
struct Record {
    kind: u16,
    id: u16,
    flags: u16,
    language: u16,
    data: Vec<u8>,
}

fn read_records(file: &[u8]) -> Vec<Record> {
    assert_eq!(
        file.len() % 4,
        0,
        "the file is a whole number of four-byte words"
    );
    let mut records = Vec::new();
    let mut at = 0;
    while at < file.len() {
        let size = u32_at(file, at) as usize;
        let header = u32_at(file, at + 4) as usize;
        assert_eq!(header, 32);
        assert_eq!(u16_at(file, at + 8), 0xFFFF, "the kind is an ordinal");
        assert_eq!(u16_at(file, at + 12), 0xFFFF, "the name is an ordinal");
        records.push(Record {
            kind: u16_at(file, at + 10),
            id: u16_at(file, at + 14),
            flags: u16_at(file, at + 20),
            language: u16_at(file, at + 22),
            data: file[at + header..at + header + size].to_vec(),
        });
        at += align(header + size);
    }
    records
}

fn record(records: &[Record], kind: u16) -> &Record {
    let found: Vec<&Record> = records
        .iter()
        .filter(|record| record.kind == kind)
        .collect();
    assert_eq!(found.len(), 1, "exactly one record of kind {kind}");
    found[0]
}

/// One node of the version tree.
struct Node {
    key: String,
    value: Vec<u8>,
    children: Vec<Node>,
}

fn parse(node: &[u8]) -> Node {
    let length = u16_at(node, 0) as usize;
    let value_length = u16_at(node, 2) as usize;
    let value_kind = u16_at(node, 4);
    let key_units = node[6..]
        .as_chunks::<2>()
        .0
        .iter()
        .position(|pair| *pair == [0, 0])
        .expect("the key ends")
        + 1;
    let mut at = align(6 + 2 * key_units);
    // Text is counted in characters, binary data in bytes.
    let value_size = if value_kind == 0 {
        value_length
    } else {
        2 * value_length
    };
    let value = node[at..at + value_size].to_vec();
    at = align(at + value_size);
    let mut children = Vec::new();
    while at < length {
        let child = u16_at(node, at) as usize;
        assert!(
            child >= 6 && at + child <= length,
            "a child ends inside its parent"
        );
        children.push(parse(&node[at..at + child]));
        at += child;
    }
    Node {
        key: utf16(&node[6..6 + 2 * key_units]),
        value,
        children,
    }
}

fn version_tree(file: &[u8]) -> Node {
    parse(&record(&read_records(file), 16).data)
}

/// An icon file with two tiny images, made for the test: a 16 px one and a
/// 32 px one, three and four bytes long.
fn small_icon() -> Vec<u8> {
    let images: [&[u8]; 2] = [&[0xAA, 0xBB, 0xCC], &[0x11, 0x22, 0x33, 0x44]];
    let sizes = [16u8, 32];
    let mut ico = vec![0, 0, 1, 0, 2, 0];
    let mut offset = 6 + 16 * images.len();
    for (image, size) in images.iter().zip(sizes) {
        ico.extend_from_slice(&[size, size, 0, 0, 1, 0, 32, 0]);
        ico.extend_from_slice(&(image.len() as u32).to_le_bytes());
        ico.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += image.len();
    }
    for image in images {
        ico.extend_from_slice(image);
    }
    ico
}

#[test]
fn the_file_opens_with_the_empty_record_the_linker_expects() {
    let file = build(&small_icon(), "2.0.0", false);
    assert_eq!(file.len() % 4, 0, "the file ends on a four-byte boundary");
    // Exactly the 32 bytes the resource compiler opens its files with.
    let mut expected = vec![0u8; 32];
    expected[4] = 32;
    for at in [8, 9, 12, 13] {
        expected[at] = 0xFF;
    }
    assert_eq!(&file[..32], expected);
}

#[test]
fn every_record_has_the_shape_the_linker_reads() {
    let file = build(&small_icon(), "2.0.0", false);
    let records = read_records(&file);
    assert_eq!(records[0].data.len(), 0, "the opening record is empty");
    // The flags and the language the resource compiler gives each kind.
    let shape: Vec<(u16, u16, u16)> = records[1..]
        .iter()
        .map(|record| (record.kind, record.flags, record.language))
        .collect();
    assert_eq!(
        shape,
        [
            (3, 0x1010, 0),
            (3, 0x1010, 0),
            (14, 0x1030, 0),
            (16, 0x0030, 0),
            (24, 0x1030, 0),
        ],
        "icons, the group, the version, the manifest; language neutral as the 1.1.0 exe"
    );
}

#[test]
fn the_manifest_carries_the_needles_windows_reads() {
    // The manifest is the reason the exe starts on a clean Windows
    // with the right DPI and long-path behaviour. A regression here
    // (a dropped flag) would ship silently: nothing else checks it.
    let file = build(&small_icon(), "2.1.0", false);
    let records = read_records(&file);
    let manifest = records
        .iter()
        .find(|record| record.kind == 24 && record.id == 1)
        .expect("the manifest record, at RT_MANIFEST id 1");
    let text = String::from_utf8(manifest.data.clone()).expect("the manifest is UTF-8");
    for needle in [
        "longPathAware",
        "PerMonitorV2",
        "asInvoker",
        "supportedOS",
        "8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a",
        "2.1.0.0",
    ] {
        assert!(text.contains(needle), "the manifest is missing {needle:?}");
    }
}

#[test]
fn every_icon_image_becomes_one_icon_resource() {
    let file = build(&small_icon(), "2.0.0", false);
    let records = read_records(&file);
    let icons: Vec<&Record> = records.iter().filter(|record| record.kind == 3).collect();
    assert_eq!(
        icons.iter().map(|record| record.id).collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(icons[0].data, [0xAA, 0xBB, 0xCC]);
    assert_eq!(icons[1].data, [0x11, 0x22, 0x33, 0x44]);
}

#[test]
fn the_group_points_at_the_images_in_order() {
    let file = build(&small_icon(), "2.0.0", false);
    let records = read_records(&file);
    let group = record(&records, 14);
    assert_eq!(group.id, 1);
    assert_eq!(&group.data[..6], &[0, 0, 1, 0, 2, 0]);
    assert_eq!(group.data.len(), 6 + 14 * 2);
    let first = &group.data[6..20];
    assert_eq!(first[0], 16, "the width of the first image");
    assert_eq!(&first[8..12], &[3, 0, 0, 0], "its size");
    assert_eq!(&first[12..14], &[1, 0], "its id");
    let second = &group.data[20..34];
    assert_eq!(second[0], 32, "the width of the second image");
    assert_eq!(&second[8..12], &[4, 0, 0, 0], "its size");
    assert_eq!(&second[12..14], &[2, 0], "its id");
}

#[test]
fn the_version_block_is_well_formed() {
    let file = build(&small_icon(), "2.3.4", false);
    let root = version_tree(&file);
    assert_eq!(root.key, "VS_VERSION_INFO");
    assert_eq!(root.value.len(), 52, "one VS_FIXEDFILEINFO");
    let fixed = &root.value;
    assert_eq!(u32_at(fixed, 0), 0xFEEF_04BD, "the signature");
    assert_eq!(u32_at(fixed, 4), 0x0001_0000, "the structure version");
    assert_eq!(u32_at(fixed, 8), 0x0002_0003, "file version 2.3");
    assert_eq!(u32_at(fixed, 12), 0x0004_0000, "build 4");
    assert_eq!(u32_at(fixed, 16), 0x0002_0003, "product version 2.3");
    assert_eq!(u32_at(fixed, 20), 0x0004_0000, "build 4");
    assert_eq!(u32_at(fixed, 24), 0x0000_003F, "which flags are valid");
    assert_eq!(u32_at(fixed, 28), 0, "a release build");
    assert_eq!(
        u32_at(fixed, 32),
        0x0004_0004,
        "Windows NT, 32-bit windowing"
    );
    assert_eq!(u32_at(fixed, 36), 1, "an application");
}

#[test]
fn the_version_strings_are_all_there() {
    let file = build(&small_icon(), "2.0.0", false);
    let root = version_tree(&file);
    assert_eq!(root.children.len(), 2);
    let [string_info, var_info] = root.children.as_slice() else {
        panic!("two children")
    };
    assert_eq!(string_info.key, "StringFileInfo");
    assert_eq!(var_info.key, "VarFileInfo");

    let [table] = string_info.children.as_slice() else {
        panic!("one string table")
    };
    assert_eq!(
        table.key, "000004b0",
        "language neutral, code page 1200 (Unicode)"
    );
    assert_eq!(table.children.len(), 7);
    for (key, value) in [
        ("CompanyName", "iK4w4"),
        ("FileDescription", "Folio"),
        ("FileVersion", "2.0.0"),
        ("InternalName", "Folio"),
        ("OriginalFilename", "Folio.exe"),
        ("ProductName", "Folio"),
        ("ProductVersion", "2.0.0"),
    ] {
        let found: Vec<&Node> = table
            .children
            .iter()
            .filter(|child| child.key == key)
            .collect();
        assert_eq!(found.len(), 1, "exactly one string named {key}");
        assert_eq!(utf16(&found[0].value), value);
    }

    let [translation] = var_info.children.as_slice() else {
        panic!("one variable")
    };
    assert_eq!(translation.key, "Translation");
    assert_eq!(
        translation.value,
        [0, 0, 0xB0, 0x04],
        "language 0, code page 1200"
    );
}

#[test]
fn a_debug_build_says_so() {
    let root = version_tree(&build(&small_icon(), "2.0.0", true));
    assert_eq!(u32_at(&root.value, 28), 1, "VS_FF_DEBUG");
}

#[test]
fn a_pre_release_version_keeps_its_numbers() {
    let root = version_tree(&build(&small_icon(), "2.1.0-rc.1", false));
    assert_eq!(u32_at(&root.value, 8), 0x0002_0001);
    assert_eq!(u32_at(&root.value, 12), 0);
}

#[test]
fn a_broken_icon_file_is_refused() {
    let ico = small_icon();
    for cut in [0, 5, 20, ico.len() - 1] {
        let error = res::resource_file(&res::Input {
            icon: &ico[..cut],
            version: "2.0.0",
            debug: false,
        });
        assert!(error.is_err(), "a file of {cut} bytes was accepted");
    }
    for bad in [
        &[0, 1, 1, 0, 0, 0][..], // the reserved field is not zero
        &[0, 0, 2, 0, 0, 0][..], // not icons
        &[0, 0, 1, 0, 0, 0][..], // no images
        &[
            0, 0, 1, 0, 1, 0, 16, 16, 0, 0, 1, 0, 32, 0, 4, 0, 0, 0, 32, 0, 0, 0,
        ][..], // image outside the file
        &[
            0, 0, 1, 0, 1, 0, 16, 16, 0, 0, 1, 0, 32, 0, 0, 0, 0, 0, 22, 0, 0, 0,
        ][..], // empty image
    ] {
        let error = res::resource_file(&res::Input {
            icon: bad,
            version: "2.0.0",
            debug: false,
        });
        assert!(error.is_err(), "{bad:?} was accepted");
    }
}

#[test]
fn the_real_icon_file_is_accepted() {
    let ico = include_bytes!("../assets/icon.ico");
    assert_eq!(ico.len(), 28_089, "the icon 1.1.0 ships");
    let file = build(ico, "2.0.0", false);
    let records = read_records(&file);
    let icons: Vec<&Record> = records.iter().filter(|record| record.kind == 3).collect();
    assert_eq!(icons.len(), 7, "seven sizes, 16 to 256");
    let group = record(&records, 14);
    assert_eq!(&group.data[4..6], &[7, 0]);
    let widths: Vec<u8> = (0..7).map(|index| group.data[6 + 14 * index]).collect();
    assert_eq!(widths, [16, 24, 32, 48, 64, 128, 0], "0 means 256");
    // Each stored image is the icon file's own bytes, where it says they are.
    for (index, stored) in icons.iter().enumerate() {
        let entry = 6 + 16 * index;
        let size = u32_at(ico, entry + 8) as usize;
        let offset = u32_at(ico, entry + 12) as usize;
        assert_eq!(stored.data, &ico[offset..offset + size]);
        assert_eq!(&stored.data[..4], b"\x89PNG", "every size is a PNG");
    }
}
