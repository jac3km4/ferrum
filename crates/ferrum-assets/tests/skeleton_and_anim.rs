#![allow(clippy::unwrap_used, clippy::expect_used, clippy::similar_names)]

use ferrum_assets::{decode_man, decode_mdh, skeleton::dequantize_man_quaternion};
use ferrum_core::{BoneIndex, SourceMat3};
use ferrum_testkit::push_chunk;
use glam::{Mat3, Mat4, Vec3};

fn push_mat4_row_major(buf: &mut Vec<u8>, m: [[f32; 4]; 4]) {
    for row in m {
        for v in row {
            buf.extend_from_slice(&v.to_le_bytes());
        }
    }
}

/// Exact source-space rotation matrix (column-major `Mat3`) for dequantized quaternions.
fn reference_basis_matrix(raw: [u16; 3]) -> Mat3 {
    let scale = 2.1f32 / 65535.0f32;
    let mid = 32767.0f32;
    let rx = (f32::from(raw[0]) - mid) * scale;
    let ry = (f32::from(raw[1]) - mid) * scale;
    let rz = (f32::from(raw[2]) - mid) * scale;
    let len_sq = rx * rx + ry * ry + rz * rz;
    let (x, y, z, w) = if len_sq > 1.0 {
        let l = len_sq.sqrt().recip();
        (rx * l, ry * l, rz * l, 0.0)
    } else {
        (rx, ry, rz, (1.0 - len_sq).sqrt())
    };
    // Matches `animmath.cpp` columns: m[col][row]
    let c0 = Vec3::new(
        w * w + x * x - y * y - z * z,
        2.0 * (x * y - w * z),
        2.0 * (x * z + w * y),
    );
    let c1 = Vec3::new(
        2.0 * (x * y + w * z),
        w * w - x * x + y * y - z * z,
        2.0 * (y * z - w * x),
    );
    let c2 = Vec3::new(
        2.0 * (x * z - w * y),
        2.0 * (y * z + w * x),
        w * w - x * x - y * y + z * z,
    );
    Mat3::from_cols(c0, c1, c2)
}

#[test]
fn man_quaternion_dequantization_matches_reflected_basis_matrix() {
    let samples = [
        [32767u16, 32767, 32767], // identity
        [40000, 32767, 32767],    // +X rotation
        [32767, 25000, 32767],    // -Y rotation
        [32767, 32767, 45000],    // +Z rotation
        [42000, 21000, 39000],    // general 3D rotation
        [12000, 54000, 18000],    // large rotation
        [65000, 65000, 65000],    // len_sq > 1.0 clamped w = 0
        [0, 65535, 10000],        // extreme clamping
    ];

    for raw in samples {
        let q_world = dequantize_man_quaternion(raw);
        let m_from_quat = Mat3::from_quat(q_world);
        let m_reference_reflected = SourceMat3(reference_basis_matrix(raw)).to_world();

        let cols_a = [m_from_quat.x_axis, m_from_quat.y_axis, m_from_quat.z_axis];
        let cols_b = [
            m_reference_reflected.x_axis,
            m_reference_reflected.y_axis,
            m_reference_reflected.z_axis,
        ];
        for (a, b) in cols_a.into_iter().zip(cols_b) {
            let err = (a - b).length();
            assert!(
                err < 1e-5,
                "matrix mismatch for raw {raw:?}: quat={m_from_quat:?} vs reference={m_reference_reflected:?} (err={err})"
            );
        }
    }
}

#[test]
fn decode_synthetic_mdh_and_man_round_trip() {
    // Build a 2-bone .MDH with root translation (0, 100, 0) cm -> (0, 1, 0) m.
    let mut hier = Vec::new();
    hier.extend_from_slice(&3u32.to_le_bytes()); // version
    hier.extend_from_slice(&2u16.to_le_bytes()); // node_count

    // Bone 0: BIP01 (root), identity transform
    hier.extend_from_slice(b"BIP01\n");
    hier.extend_from_slice(&(-1i16).to_le_bytes());
    push_mat4_row_major(
        &mut hier,
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    );

    // Bone 1: BIP01 HEAD (parent = 0), +50 cm Y, +20 cm Z -> (0, 0.5, -0.2) m
    hier.extend_from_slice(b"BIP01 HEAD\n");
    hier.extend_from_slice(&0i16.to_le_bytes());
    push_mat4_row_major(
        &mut hier,
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 50.0],
            [0.0, 0.0, 1.0, 20.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    );

    // bbox + collision_bbox (12 floats)
    for v in [-50.0f32, 0.0, -50.0, 50.0, 180.0, 50.0] {
        hier.extend_from_slice(&v.to_le_bytes());
    }
    for v in [-40.0f32, 0.0, -40.0, 40.0, 175.0, 40.0] {
        hier.extend_from_slice(&v.to_le_bytes());
    }
    // root_translation: (0, 100, 0) cm
    for v in [0.0f32, 100.0, 0.0] {
        hier.extend_from_slice(&v.to_le_bytes());
    }
    // checksum
    hier.extend_from_slice(&0x1234_5678u32.to_le_bytes());

    let mut mdh_bytes = Vec::new();
    push_chunk(&mut mdh_bytes, 0xD100, &hier);
    push_chunk(&mut mdh_bytes, 0xD120, &[]);

    let skel = decode_mdh(&mdh_bytes).unwrap();
    assert_eq!(skel.bones.len(), 2);
    assert_eq!(skel.find_bone("bip01 head"), Some(BoneIndex(1)));
    assert_eq!(skel.checksum, 0x1234_5678);

    let world_bind = skel.compute_world_bind_poses();
    // Root bone has root_translation (0, 1, 0) m.
    assert!((world_bind[0].w_axis.truncate() - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-5);
    // Child bone has (0, 1.5, -0.2) m.
    assert!((world_bind[1].w_axis.truncate() - Vec3::new(0.0, 1.5, -0.2)).length() < 1e-5);
    for len in ferrum_testkit::truncation_lengths(mdh_bytes.len()) {
        assert!(
            decode_mdh(&mdh_bytes[..len]).is_err(),
            "truncated MDH {len} must fail"
        );
    }
    // world_bind * inverse_bind == IDENTITY.
    for (bone, wb) in skel.bones.iter().zip(&world_bind) {
        let prod = *wb * bone.inverse_bind;
        let diff = (prod - Mat4::IDENTITY)
            .to_cols_array()
            .into_iter()
            .map(f32::abs)
            .fold(0.0f32, f32::max);
        assert!(diff < 1e-5, "inverse_bind mismatch: {diff}");
    }

    // Build a synthetic .MAN with 2 frames, 1 node (BIP01).
    let mut header = Vec::new();
    header.extend_from_slice(&12u16.to_le_bytes()); // version
    header.extend_from_slice(b"S_RUNL\n");
    header.extend_from_slice(&1u32.to_le_bytes()); // layer
    header.extend_from_slice(&2u32.to_le_bytes()); // frame_count
    header.extend_from_slice(&1u32.to_le_bytes()); // node_count
    header.extend_from_slice(&25.0f32.to_le_bytes()); // fps
    header.extend_from_slice(&25.0f32.to_le_bytes()); // fps_source
    header.extend_from_slice(&0.0f32.to_le_bytes()); // sample_pos_min
    header.extend_from_slice(&1.0f32.to_le_bytes()); // sample_pos_scale
    for v in [0.0f32; 6] {
        header.extend_from_slice(&v.to_le_bytes());
    }
    header.extend_from_slice(b"S_RUNL\n");

    let mut samples = Vec::new();
    samples.extend_from_slice(&0x1234_5678u32.to_le_bytes()); // checksum
    samples.extend_from_slice(&0u32.to_le_bytes()); // node_indices[0] = 0
    // Frame 0: identity rot, pos (0, 100, 0) cm -> (0, 1, 0) m
    for u in [32767u16, 32767, 32767, 0, 100, 0] {
        samples.extend_from_slice(&u.to_le_bytes());
    }
    // Frame 1: identity rot, pos (0, 100, 50) cm -> (0, 1, -0.5) m
    for u in [32767u16, 32767, 32767, 0, 100, 50] {
        samples.extend_from_slice(&u.to_le_bytes());
    }

    let mut man_bytes = Vec::new();
    push_chunk(&mut man_bytes, 0xA020, &header);
    push_chunk(&mut man_bytes, 0xA090, &samples);

    let clip = decode_man(&man_bytes).unwrap();
    assert_eq!(clip.name, "S_RUNL");
    assert_eq!(clip.next, "S_RUNL");
    assert_eq!(clip.frame_count, 2);
    assert_eq!(clip.node_count, 1);
    assert!((clip.duration_secs() - 0.08).abs() < 1e-6);
    assert!((clip.sample(0, 0).unwrap().translation - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-5);
    assert!((clip.sample(1, 0).unwrap().translation - Vec3::new(0.0, 1.0, -0.5)).length() < 1e-5);
    for len in ferrum_testkit::truncation_lengths(man_bytes.len()) {
        assert!(
            decode_man(&man_bytes[..len]).is_err(),
            "truncated MAN {len} must fail"
        );
    }
}
