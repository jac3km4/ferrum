//! Synthetic `ZenGin` archive fixture builders (`ASCII`, `BINARY`, `BIN_SAFE`).

use std::collections::BTreeMap;

use ferrum_assets::ArchiveEncoding;

#[derive(Clone, Debug)]
enum ArchiveField {
    String(String, String),
    I32(String, i32),
    U8(String, u8),
    U16(String, u16),
    F32(String, f32),
    Bool(String, bool),
    Enum(String, u32),
    Color(String, [u8; 4]),
    Vec3(String, [f32; 3]),
    Aabb(String, [f32; 6]),
    Mat3RowMajor(String, [f32; 9]),
    Raw(String, Vec<u8>),
    Child(ArchiveObjectSpec),
    Reference { name: String, target_index: u32 },
    NullObject { name: String },
}

#[derive(Clone, Debug)]
struct ArchiveObjectSpec {
    name: String,
    class_name: String,
    version: u16,
    fields: Vec<ArchiveField>,
}

/// Synthetic archive builder emitting identical object graphs in `ASCII`, `BINARY`, or `BIN_SAFE`.
#[derive(Clone, Debug)]
pub struct ArchiveBuilder {
    encoding: ArchiveEncoding,
    save_game: bool,
    objects: Vec<ArchiveObjectSpec>,
}

impl ArchiveBuilder {
    pub fn new(encoding: ArchiveEncoding) -> Self {
        Self {
            encoding,
            save_game: false,
            objects: Vec::new(),
        }
    }

    pub fn encoding(&self) -> ArchiveEncoding {
        self.encoding
    }

    pub fn save_game(mut self, save_game: bool) -> Self {
        self.save_game = save_game;
        self
    }

    pub fn object(
        mut self,
        class_name: &str,
        version: u16,
        build: impl FnOnce(&mut ObjectBuilder),
    ) -> Self {
        self.objects
            .push(build_object_spec("%", class_name, version, build));
        self
    }

    pub fn named_object(
        mut self,
        name: &str,
        class_name: &str,
        version: u16,
        build: impl FnOnce(&mut ObjectBuilder),
    ) -> Self {
        self.objects
            .push(build_object_spec(name, class_name, version, build));
        self
    }

    pub fn build(self) -> Vec<u8> {
        let total_objects = count_archive_objects(&self.objects);
        match self.encoding {
            ArchiveEncoding::Ascii => {
                build_ascii_archive(&self.objects, self.save_game, total_objects)
            }
            ArchiveEncoding::Binary => {
                build_binary_archive(&self.objects, self.save_game, total_objects)
            }
            ArchiveEncoding::BinSafe => {
                build_binsafe_archive(&self.objects, self.save_game, total_objects)
            }
        }
    }
}

/// Field builder passed into [`ArchiveBuilder::object`].
#[derive(Clone, Debug, Default)]
pub struct ObjectBuilder {
    fields: Vec<ArchiveField>,
}

impl ObjectBuilder {
    pub fn string(&mut self, name: &str, value: &str) -> &mut Self {
        self.fields
            .push(ArchiveField::String(name.to_string(), value.to_string()));
        self
    }

    pub fn i32(&mut self, name: &str, value: i32) -> &mut Self {
        self.fields.push(ArchiveField::I32(name.to_string(), value));
        self
    }

    pub fn u8(&mut self, name: &str, value: u8) -> &mut Self {
        self.fields.push(ArchiveField::U8(name.to_string(), value));
        self
    }

    pub fn u16(&mut self, name: &str, value: u16) -> &mut Self {
        self.fields.push(ArchiveField::U16(name.to_string(), value));
        self
    }

    pub fn f32(&mut self, name: &str, value: f32) -> &mut Self {
        self.fields.push(ArchiveField::F32(name.to_string(), value));
        self
    }

    pub fn bool(&mut self, name: &str, value: bool) -> &mut Self {
        self.fields
            .push(ArchiveField::Bool(name.to_string(), value));
        self
    }

    pub fn enum_val(&mut self, name: &str, value: u32) -> &mut Self {
        self.fields
            .push(ArchiveField::Enum(name.to_string(), value));
        self
    }

    /// Appends an RGBA color (automatically converted to BGRA on `BINARY`/`BIN_SAFE` wire formats).
    pub fn color(&mut self, name: &str, rgba: [u8; 4]) -> &mut Self {
        self.fields
            .push(ArchiveField::Color(name.to_string(), rgba));
        self
    }

    pub fn vec3(&mut self, name: &str, value: [f32; 3]) -> &mut Self {
        self.fields
            .push(ArchiveField::Vec3(name.to_string(), value));
        self
    }

    pub fn aabb(&mut self, name: &str, min: [f32; 3], max: [f32; 3]) -> &mut Self {
        self.fields.push(ArchiveField::Aabb(
            name.to_string(),
            [min[0], min[1], min[2], max[0], max[1], max[2]],
        ));
        self
    }

    pub fn mat3_row_major(&mut self, name: &str, value: [f32; 9]) -> &mut Self {
        self.fields
            .push(ArchiveField::Mat3RowMajor(name.to_string(), value));
        self
    }

    pub fn raw(&mut self, name: &str, bytes: &[u8]) -> &mut Self {
        self.fields
            .push(ArchiveField::Raw(name.to_string(), bytes.to_vec()));
        self
    }

    pub fn child(
        &mut self,
        name: &str,
        class_name: &str,
        version: u16,
        build: impl FnOnce(&mut ObjectBuilder),
    ) -> &mut Self {
        self.fields.push(ArchiveField::Child(build_object_spec(
            name, class_name, version, build,
        )));
        self
    }

    pub fn reference(&mut self, name: &str, target_index: u32) -> &mut Self {
        self.fields.push(ArchiveField::Reference {
            name: name.to_string(),
            target_index,
        });
        self
    }

    pub fn null_object(&mut self, name: &str) -> &mut Self {
        self.fields.push(ArchiveField::NullObject {
            name: name.to_string(),
        });
        self
    }
}

fn build_object_spec(
    name: &str,
    class_name: &str,
    version: u16,
    build: impl FnOnce(&mut ObjectBuilder),
) -> ArchiveObjectSpec {
    let mut builder = ObjectBuilder::default();
    build(&mut builder);
    ArchiveObjectSpec {
        name: name.to_string(),
        class_name: class_name.to_string(),
        version,
        fields: builder.fields,
    }
}

fn count_archive_objects(objects: &[ArchiveObjectSpec]) -> u32 {
    let mut count = 0u32;
    for obj in objects {
        count += 1;
        for field in &obj.fields {
            if let ArchiveField::Child(child) = field {
                count += count_archive_objects(std::slice::from_ref(child));
            }
        }
    }
    count
}

fn write_common_archive_header(out: &mut Vec<u8>, archiver: &str, encoding: &str, save_game: bool) {
    out.extend_from_slice(b"ZenGin Archive\n");
    out.extend_from_slice(b"ver 1\n");
    out.extend_from_slice(archiver.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(encoding.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(if save_game {
        b"saveGame 1\n"
    } else {
        b"saveGame 0\n"
    });
    out.extend_from_slice(b"date 15.3.2001 12:00:00\n");
    out.extend_from_slice(b"user FerrumTestkit\n");
    out.extend_from_slice(b"END\n");
}

fn push_hex(out: &mut Vec<u8>, bytes: &[u8]) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for &b in bytes {
        out.push(HEX[usize::from(b >> 4)]);
        out.push(HEX[usize::from(b & 0x0F)]);
    }
}

fn build_ascii_archive(
    objects: &[ArchiveObjectSpec],
    save_game: bool,
    total_objects: u32,
) -> Vec<u8> {
    fn emit_indent(out: &mut Vec<u8>, depth: usize) {
        for _ in 0..depth {
            out.push(b'\t');
        }
    }

    fn emit_obj(out: &mut Vec<u8>, obj: &ArchiveObjectSpec, depth: usize, next_index: &mut u32) {
        let idx = *next_index;
        *next_index += 1;
        emit_indent(out, depth);
        out.extend_from_slice(
            format!(
                "[{} {} {} {}]\n",
                obj.name, obj.class_name, obj.version, idx
            )
            .as_bytes(),
        );

        for field in &obj.fields {
            match field {
                ArchiveField::String(k, v) => {
                    emit_indent(out, depth + 1);
                    out.extend_from_slice(format!("{k}=string:{v}\n").as_bytes());
                }
                ArchiveField::I32(k, v) => {
                    emit_indent(out, depth + 1);
                    out.extend_from_slice(format!("{k}=int:{v}\n").as_bytes());
                }
                ArchiveField::U8(k, v) => {
                    emit_indent(out, depth + 1);
                    out.extend_from_slice(format!("{k}=int:{v}\n").as_bytes());
                }
                ArchiveField::U16(k, v) => {
                    emit_indent(out, depth + 1);
                    out.extend_from_slice(format!("{k}=int:{v}\n").as_bytes());
                }
                ArchiveField::F32(k, v) => {
                    emit_indent(out, depth + 1);
                    out.extend_from_slice(format!("{k}=float:{v}\n").as_bytes());
                }
                ArchiveField::Bool(key, v) => {
                    emit_indent(out, depth + 1);
                    out.extend_from_slice(format!("{key}=bool:{}\n", u8::from(*v)).as_bytes());
                }
                ArchiveField::Enum(key, v) => {
                    emit_indent(out, depth + 1);
                    out.extend_from_slice(format!("{key}=enum:{v}\n").as_bytes());
                }
                ArchiveField::Color(key, [r, g, b, a]) => {
                    emit_indent(out, depth + 1);
                    out.extend_from_slice(format!("{key}=color:{r} {g} {b} {a}\n").as_bytes());
                }
                ArchiveField::Vec3(k, [x, y, z]) => {
                    emit_indent(out, depth + 1);
                    out.extend_from_slice(format!("{k}=vec3:{x} {y} {z}\n").as_bytes());
                }
                ArchiveField::Aabb(k, f) => {
                    emit_indent(out, depth + 1);
                    out.extend_from_slice(
                        format!(
                            "{k}=rawFloat:{} {} {} {} {} {}\n",
                            f[0], f[1], f[2], f[3], f[4], f[5]
                        )
                        .as_bytes(),
                    );
                }
                ArchiveField::Mat3RowMajor(k, m) => {
                    emit_indent(out, depth + 1);
                    out.extend_from_slice(format!("{k}=raw:").as_bytes());
                    for val in m {
                        push_hex(out, &val.to_le_bytes());
                    }
                    out.push(b'\n');
                }
                ArchiveField::Raw(k, bytes) => {
                    emit_indent(out, depth + 1);
                    out.extend_from_slice(format!("{k}=raw:").as_bytes());
                    push_hex(out, bytes);
                    out.push(b'\n');
                }
                ArchiveField::Child(child) => emit_obj(out, child, depth + 1, next_index),
                ArchiveField::Reference { name, target_index } => {
                    emit_indent(out, depth + 1);
                    out.push(b'[');
                    out.extend_from_slice(name.as_bytes());
                    out.extend_from_slice(b" \xA7 0 ");
                    out.extend_from_slice(target_index.to_string().as_bytes());
                    out.extend_from_slice(b"]\n");
                    emit_indent(out, depth + 1);
                    out.extend_from_slice(b"[]\n");
                }
                ArchiveField::NullObject { name } => {
                    emit_indent(out, depth + 1);
                    out.extend_from_slice(format!("[{name} % 0 0]\n").as_bytes());
                    emit_indent(out, depth + 1);
                    out.extend_from_slice(b"[]\n");
                }
            }
        }

        emit_indent(out, depth);
        out.extend_from_slice(b"[]\n");
    }

    let mut out = Vec::new();
    write_common_archive_header(&mut out, "zCArchiverGeneric", "ASCII", save_game);
    out.extend_from_slice(format!("objects {total_objects}\nEND\n\n").as_bytes());
    let mut next_index = 0u32;
    for obj in objects {
        emit_obj(&mut out, obj, 0, &mut next_index);
    }
    out
}

fn build_binary_archive(
    objects: &[ArchiveObjectSpec],
    save_game: bool,
    total_objects: u32,
) -> Vec<u8> {
    fn emit_obj(out: &mut Vec<u8>, obj: &ArchiveObjectSpec, next_index: &mut u32) {
        let idx = *next_index;
        *next_index += 1;

        let start = out.len();
        out.extend_from_slice(&0u32.to_le_bytes()); // chunk size patched at end
        out.extend_from_slice(&obj.version.to_le_bytes());
        out.extend_from_slice(&idx.to_le_bytes());
        out.extend_from_slice(obj.name.as_bytes());
        out.push(0);
        out.extend_from_slice(obj.class_name.as_bytes());
        out.push(0);

        for field in &obj.fields {
            match field {
                ArchiveField::String(_, v) => {
                    out.extend_from_slice(v.as_bytes());
                    out.push(0);
                }
                ArchiveField::I32(_, v) => out.extend_from_slice(&v.to_le_bytes()),
                ArchiveField::U8(_, v) => out.push(*v),
                ArchiveField::U16(_, v) => out.extend_from_slice(&v.to_le_bytes()),
                ArchiveField::F32(_, v) => out.extend_from_slice(&v.to_le_bytes()),
                ArchiveField::Bool(_, v) => out.push(u8::from(*v)),
                ArchiveField::Enum(_, v) => out.push(*v as u8),
                ArchiveField::Color(_, [r, g, b, a]) => out.extend_from_slice(&[*b, *g, *r, *a]),
                ArchiveField::Vec3(_, v) => {
                    for f in v {
                        out.extend_from_slice(&f.to_le_bytes());
                    }
                }
                ArchiveField::Aabb(_, f) => {
                    for val in f {
                        out.extend_from_slice(&val.to_le_bytes());
                    }
                }
                ArchiveField::Mat3RowMajor(_, m) => {
                    for val in m {
                        out.extend_from_slice(&val.to_le_bytes());
                    }
                }
                ArchiveField::Raw(_, bytes) => out.extend_from_slice(bytes),
                ArchiveField::Child(child) => emit_obj(out, child, next_index),
                ArchiveField::Reference { name, target_index } => {
                    let ref_start = out.len();
                    out.extend_from_slice(&0u32.to_le_bytes());
                    out.extend_from_slice(&0u16.to_le_bytes());
                    out.extend_from_slice(&target_index.to_le_bytes());
                    out.extend_from_slice(name.as_bytes());
                    out.push(0);
                    out.push(0xA7);
                    out.push(0);
                    let ref_len = (out.len() - ref_start) as u32;
                    out[ref_start..ref_start + 4].copy_from_slice(&ref_len.to_le_bytes());
                }
                ArchiveField::NullObject { name } => {
                    let null_start = out.len();
                    out.extend_from_slice(&0u32.to_le_bytes());
                    out.extend_from_slice(&0u16.to_le_bytes());
                    out.extend_from_slice(&0u32.to_le_bytes());
                    out.extend_from_slice(name.as_bytes());
                    out.push(0);
                    out.extend_from_slice(b"%\0");
                    let null_len = (out.len() - null_start) as u32;
                    out[null_start..null_start + 4].copy_from_slice(&null_len.to_le_bytes());
                }
            }
        }

        let chunk_len = (out.len() - start) as u32;
        out[start..start + 4].copy_from_slice(&chunk_len.to_le_bytes());
    }

    let mut out = Vec::new();
    write_common_archive_header(&mut out, "zCArchiverGeneric", "BINARY", save_game);
    out.extend_from_slice(format!("objects {total_objects}\nEND\n\n").as_bytes());
    let mut next_index = 0u32;
    for obj in objects {
        emit_obj(&mut out, obj, &mut next_index);
    }
    out
}

fn build_binsafe_archive(
    objects: &[ArchiveObjectSpec],
    save_game: bool,
    total_objects: u32,
) -> Vec<u8> {
    const TAG_STRING: u8 = 0x01;
    const TAG_INT: u8 = 0x02;
    const TAG_FLOAT: u8 = 0x03;
    const TAG_BYTE: u8 = 0x04;
    const TAG_WORD: u8 = 0x05;
    const TAG_BOOL: u8 = 0x06;
    const TAG_VEC3: u8 = 0x07;
    const TAG_COLOR: u8 = 0x08;
    const TAG_RAW: u8 = 0x09;
    const TAG_RAW_FLOAT: u8 = 0x10;
    const TAG_ENUM: u8 = 0x11;
    const TAG_HASH: u8 = 0x12;

    fn intern_key(
        key: &str,
        key_map: &mut BTreeMap<String, u32>,
        key_order: &mut Vec<String>,
    ) -> u32 {
        if let Some(&idx) = key_map.get(key) {
            return idx;
        }
        let idx = key_order.len() as u32;
        key_order.push(key.to_string());
        key_map.insert(key.to_string(), idx);
        idx
    }

    fn emit_key_and_tag(
        out: &mut Vec<u8>,
        key: &str,
        tag: u8,
        key_map: &mut BTreeMap<String, u32>,
        key_order: &mut Vec<String>,
    ) {
        let idx = intern_key(key, key_map, key_order);
        out.push(TAG_HASH);
        out.extend_from_slice(&idx.to_le_bytes());
        out.push(tag);
    }

    fn emit_obj_string(out: &mut Vec<u8>, bytes: &[u8]) {
        out.push(TAG_STRING);
        out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(bytes);
    }

    fn emit_obj(
        out: &mut Vec<u8>,
        obj: &ArchiveObjectSpec,
        next_index: &mut u32,
        key_map: &mut BTreeMap<String, u32>,
        key_order: &mut Vec<String>,
    ) {
        let idx = *next_index;
        *next_index += 1;

        let header = format!("[{} {} {} {}]", obj.name, obj.class_name, obj.version, idx);
        emit_obj_string(out, header.as_bytes());

        for field in &obj.fields {
            match field {
                ArchiveField::String(k, v) => {
                    emit_key_and_tag(out, k, TAG_STRING, key_map, key_order);
                    out.extend_from_slice(&(v.len() as u16).to_le_bytes());
                    out.extend_from_slice(v.as_bytes());
                }
                ArchiveField::I32(k, v) => {
                    emit_key_and_tag(out, k, TAG_INT, key_map, key_order);
                    out.extend_from_slice(&v.to_le_bytes());
                }
                ArchiveField::U8(k, v) => {
                    emit_key_and_tag(out, k, TAG_BYTE, key_map, key_order);
                    out.push(*v);
                }
                ArchiveField::U16(k, v) => {
                    emit_key_and_tag(out, k, TAG_WORD, key_map, key_order);
                    out.extend_from_slice(&v.to_le_bytes());
                }
                ArchiveField::F32(k, v) => {
                    emit_key_and_tag(out, k, TAG_FLOAT, key_map, key_order);
                    out.extend_from_slice(&v.to_le_bytes());
                }
                ArchiveField::Bool(k, v) => {
                    emit_key_and_tag(out, k, TAG_BOOL, key_map, key_order);
                    out.extend_from_slice(&u32::from(*v).to_le_bytes());
                }
                ArchiveField::Enum(k, v) => {
                    emit_key_and_tag(out, k, TAG_ENUM, key_map, key_order);
                    out.extend_from_slice(&v.to_le_bytes());
                }
                ArchiveField::Color(key, [r, g, b, a]) => {
                    emit_key_and_tag(out, key, TAG_COLOR, key_map, key_order);
                    out.extend_from_slice(&[*b, *g, *r, *a]);
                }
                ArchiveField::Vec3(k, v) => {
                    emit_key_and_tag(out, k, TAG_VEC3, key_map, key_order);
                    for f in v {
                        out.extend_from_slice(&f.to_le_bytes());
                    }
                }
                ArchiveField::Aabb(k, f) => {
                    emit_key_and_tag(out, k, TAG_RAW_FLOAT, key_map, key_order);
                    out.extend_from_slice(&24u16.to_le_bytes());
                    for val in f {
                        out.extend_from_slice(&val.to_le_bytes());
                    }
                }
                ArchiveField::Mat3RowMajor(k, m) => {
                    emit_key_and_tag(out, k, TAG_RAW, key_map, key_order);
                    out.extend_from_slice(&36u16.to_le_bytes());
                    for val in m {
                        out.extend_from_slice(&val.to_le_bytes());
                    }
                }
                ArchiveField::Raw(k, bytes) => {
                    emit_key_and_tag(out, k, TAG_RAW, key_map, key_order);
                    out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
                    out.extend_from_slice(bytes);
                }
                ArchiveField::Child(child) => emit_obj(out, child, next_index, key_map, key_order),
                ArchiveField::Reference { name, target_index } => {
                    let mut ref_bytes = Vec::new();
                    ref_bytes.push(b'[');
                    ref_bytes.extend_from_slice(name.as_bytes());
                    ref_bytes.extend_from_slice(b" \xA7 0 ");
                    ref_bytes.extend_from_slice(target_index.to_string().as_bytes());
                    ref_bytes.push(b']');
                    emit_obj_string(out, &ref_bytes);
                    emit_obj_string(out, b"[]");
                }
                ArchiveField::NullObject { name } => {
                    let hdr = format!("[{name} % 0 0]");
                    emit_obj_string(out, hdr.as_bytes());
                    emit_obj_string(out, b"[]");
                }
            }
        }

        emit_obj_string(out, b"[]");
    }

    let mut out = Vec::new();
    write_common_archive_header(&mut out, "zCArchiverBinSafe", "BIN_SAFE", save_game);
    out.extend_from_slice(&2u32.to_le_bytes()); // bs_version
    out.extend_from_slice(&total_objects.to_le_bytes());
    let hash_off_pos = out.len();
    out.extend_from_slice(&0u32.to_le_bytes()); // hash_table_offset patched later

    let mut key_map = BTreeMap::new();
    let mut key_order = Vec::new();
    let mut next_index = 0u32;
    for obj in objects {
        emit_obj(&mut out, obj, &mut next_index, &mut key_map, &mut key_order);
    }

    let hash_table_offset = out.len() as u32;
    out[hash_off_pos..hash_off_pos + 4].copy_from_slice(&hash_table_offset.to_le_bytes());

    out.extend_from_slice(&(key_order.len() as u32).to_le_bytes());
    for (insertion_idx, key) in key_order.iter().enumerate() {
        out.extend_from_slice(&(key.len() as u16).to_le_bytes());
        out.extend_from_slice(&(insertion_idx as u16).to_le_bytes());
        let mut hash_val = 0u32;
        for &b in key.as_bytes() {
            hash_val = hash_val.wrapping_mul(0x21).wrapping_add(u32::from(b));
        }
        out.extend_from_slice(&(hash_val % 0x61).to_le_bytes());
        out.extend_from_slice(key.as_bytes());
    }

    out
}
