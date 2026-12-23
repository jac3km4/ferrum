#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::trivially_copy_pass_by_ref
)]

pub(crate) fn fourcc(id: &[u8; 4]) -> Vec<u8> {
    id.to_vec()
}

pub(crate) fn chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len() + (payload.len() & 1));
    out.extend_from_slice(id);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    if !payload.len().is_multiple_of(2) {
        out.push(0);
    }
    out
}

pub(crate) fn list(form: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut inner = Vec::with_capacity(4 + payload.len());
    inner.extend_from_slice(form);
    inner.extend_from_slice(payload);
    chunk(b"LIST", &inner)
}

pub(crate) fn riff(form: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + payload.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((payload.len() + 4) as u32).to_le_bytes());
    out.extend_from_slice(form);
    out.extend_from_slice(payload);
    out
}

pub(crate) fn unfo(name: &str) -> Vec<u8> {
    let mut payload = Vec::new();
    for unit in name.encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }
    payload.extend_from_slice(&0u16.to_le_bytes());
    list(b"UNFO", &chunk(b"UNAM", &payload))
}

pub(crate) fn utf16z(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

pub(crate) fn asciiz(text: &str) -> Vec<u8> {
    let mut out = text.as_bytes().to_vec();
    out.push(0);
    out
}

pub(crate) fn guid(seed: u8) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = seed.wrapping_add(i as u8);
    }
    out
}

pub(crate) fn dls_reference(name: &str, file: &str, guid_seed: u8) -> Vec<u8> {
    let mut refh = Vec::new();
    refh.extend_from_slice(&guid(guid_seed));
    refh.extend_from_slice(&1u32.to_le_bytes());
    let mut payload = Vec::new();
    payload.extend_from_slice(&chunk(b"refh", &refh));
    payload.extend_from_slice(&chunk(b"guid", &guid(guid_seed + 1)));
    payload.extend_from_slice(&chunk(b"name", &utf16z(name)));
    payload.extend_from_slice(&chunk(b"file", &utf16z(file)));
    let _ = fourcc(b"UNFO");
    list(b"DMRF", &payload)
}

pub(crate) fn build_dmbd_with_reference(name: &str, patch: u32, file: &str) -> Vec<u8> {
    let mut bins = Vec::new();
    bins.extend_from_slice(&patch.to_le_bytes());
    bins.extend_from_slice(&0u32.to_le_bytes()); // assign_patch
    for _ in 0..4 {
        bins.extend_from_slice(&0u32.to_le_bytes()); // note ranges
    }
    bins.extend_from_slice(&0u32.to_le_bytes()); // channel
    bins.extend_from_slice(&3u32.to_le_bytes()); // VALID_PATCH | VALID_BANKSELECT
    bins.push(64); // pan
    bins.push(127); // volume
    bins.extend_from_slice(&0i16.to_le_bytes()); // transpose
    bins.extend_from_slice(&0u32.to_le_bytes()); // channel_priority
    let mut lbin_payload = chunk(b"bins", &bins);
    lbin_payload.extend_from_slice(&dls_reference(name, file, 30));
    let instrument_list = list(b"lbin", &lbin_payload);
    let lbil = list(b"lbil", &instrument_list);
    let mut payload = Vec::new();
    payload.extend_from_slice(&chunk(b"guid", &guid(7)));
    payload.extend_from_slice(&unfo(name));
    payload.extend_from_slice(&lbil);
    riff(b"DMBD", &payload)
}

pub(crate) fn build_dls() -> Vec<u8> {
    // 16-bit mono PCM sine-ish ramp at 44.1 kHz, 4096 frames, no loop required.
    let frames = 4096usize;
    let mut pcm = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let phase = (i as f32 / frames as f32) * std::f32::consts::TAU;
        let sample = (phase.sin() * 0.6 * 32767.0) as i16;
        pcm.extend_from_slice(&sample.to_le_bytes());
    }
    let mut fmt = Vec::new();
    fmt.extend_from_slice(&1u16.to_le_bytes()); // PCM
    fmt.extend_from_slice(&1u16.to_le_bytes()); // mono
    fmt.extend_from_slice(&44_100u32.to_le_bytes());
    fmt.extend_from_slice(&(44_100u32 * 2).to_le_bytes());
    fmt.extend_from_slice(&2u16.to_le_bytes());
    fmt.extend_from_slice(&16u16.to_le_bytes());
    let mut wsmp = Vec::new();
    wsmp.extend_from_slice(&20u32.to_le_bytes());
    wsmp.extend_from_slice(&60u16.to_le_bytes()); // unity note
    wsmp.extend_from_slice(&0i16.to_le_bytes()); // fine tune
    wsmp.extend_from_slice(&0i32.to_le_bytes()); // gain
    wsmp.extend_from_slice(&0u32.to_le_bytes()); // flags
    wsmp.extend_from_slice(&0u32.to_le_bytes()); // loops
    let mut wave_payload = Vec::new();
    wave_payload.extend_from_slice(&list(b"INFO", &chunk(b"INAM", &asciiz("Sine"))));
    wave_payload.extend_from_slice(&chunk(b"fmt ", &fmt));
    wave_payload.extend_from_slice(&chunk(b"data", &pcm));
    wave_payload.extend_from_slice(&chunk(b"wsmp", &wsmp));
    let wave = list(b"wave", &wave_payload);
    let wvpl = list(b"wvpl", &wave);

    let mut rgnh = Vec::new();
    rgnh.extend_from_slice(&0u16.to_le_bytes());
    rgnh.extend_from_slice(&127u16.to_le_bytes());
    rgnh.extend_from_slice(&0u16.to_le_bytes());
    rgnh.extend_from_slice(&127u16.to_le_bytes());
    rgnh.extend_from_slice(&0u16.to_le_bytes());
    rgnh.extend_from_slice(&0u16.to_le_bytes());
    let mut region_payload = Vec::new();
    region_payload.extend_from_slice(&chunk(b"rgnh", &rgnh));
    region_payload.extend_from_slice(&chunk(b"wsmp", &wsmp));
    let mut wlnk = Vec::new();
    wlnk.extend_from_slice(&0u16.to_le_bytes());
    wlnk.extend_from_slice(&0u16.to_le_bytes());
    wlnk.extend_from_slice(&0u32.to_le_bytes());
    wlnk.extend_from_slice(&0u32.to_le_bytes()); // wave index 0
    region_payload.extend_from_slice(&chunk(b"wlnk", &wlnk));
    let lrgn = list(b"lrgn", &list(b"rgn ", &region_payload));

    let mut ins_payload = Vec::new();
    let mut insh = Vec::new();
    insh.extend_from_slice(&1u32.to_le_bytes()); // region count
    insh.extend_from_slice(&0u32.to_le_bytes()); // bank
    insh.extend_from_slice(&0u32.to_le_bytes()); // patch
    ins_payload.extend_from_slice(&chunk(b"insh", &insh));
    ins_payload.extend_from_slice(&chunk(b"dlid", &guid(1)));
    ins_payload.extend_from_slice(&list(b"INFO", &chunk(b"INAM", &asciiz("TestInstrument"))));
    ins_payload.extend_from_slice(&lrgn);
    let lins = list(b"lins", &list(b"ins ", &ins_payload));

    let mut dls_payload = Vec::new();
    dls_payload.extend_from_slice(&chunk(b"dlid", &guid(2)));
    let mut vers = Vec::new();
    vers.extend_from_slice(&0x0001_0000u32.to_le_bytes());
    vers.extend_from_slice(&0x0001_0000u32.to_le_bytes());
    dls_payload.extend_from_slice(&chunk(b"vers", &vers));
    dls_payload.extend_from_slice(&chunk(b"colh", &1u32.to_le_bytes()));
    dls_payload.extend_from_slice(&lins);
    dls_payload.extend_from_slice(&wvpl);
    riff(b"DLS ", &dls_payload)
}

pub(crate) fn build_style() -> Vec<u8> {
    let style_guid = guid(11);
    let part_guid = guid(12);
    let mut styh = Vec::new();
    styh.extend_from_slice(&[4, 4]);
    styh.extend_from_slice(&2u16.to_le_bytes());
    styh.extend_from_slice(&120.0f64.to_le_bytes());

    let mut prth = Vec::new();
    prth.extend_from_slice(&[4, 4]);
    prth.extend_from_slice(&2u16.to_le_bytes());
    for i in 0..32u32 {
        let value: u32 = if i == 0 { 0x7FFF_FFFF } else { 0 };
        prth.extend_from_slice(&value.to_le_bytes());
    }
    prth.extend_from_slice(&part_guid);
    prth.extend_from_slice(&1u16.to_le_bytes()); // length measures
    prth.extend_from_slice(&[0, 0, 0, 0]); // play mode FIXED, invert upper/lower, pad

    let mut note = Vec::new();
    note.extend_from_slice(&0u32.to_le_bytes()); // grid start
    note.extend_from_slice(&1u32.to_le_bytes()); // variation 1
    note.extend_from_slice(&1536u32.to_le_bytes()); // duration
    note.extend_from_slice(&0i16.to_le_bytes());
    note.extend_from_slice(&60u16.to_le_bytes()); // music value = 60
    note.push(100); // velocity
    note.extend_from_slice(&[0, 0, 0, 0, 0]); // ranges, inversion, flags FIXED
    note.extend_from_slice(&[0, 0]); // pad to item_size 24
    let mut note_chunk = Vec::new();
    note_chunk.extend_from_slice(&24u32.to_le_bytes());
    note_chunk.extend_from_slice(&note);
    let part_list = list(b"part", &{
        let mut p = chunk(b"prth", &prth);
        p.extend_from_slice(&chunk(b"note", &note_chunk));
        p
    });

    let mut prfc = Vec::new();
    prfc.extend_from_slice(&part_guid);
    prfc.extend_from_slice(&0u16.to_le_bytes());
    prfc.push(0); // variation lock
    prfc.push(0); // subchord level
    prfc.push(0); // priority
    prfc.push(0); // variation type sequential
    let pref = list(b"pref", &chunk(b"prfc", &prfc));

    let mut ptnh = Vec::new();
    ptnh.extend_from_slice(&[4, 4]);
    ptnh.extend_from_slice(&2u16.to_le_bytes());
    ptnh.push(0); // groove bottom
    ptnh.push(100); // groove top
    ptnh.extend_from_slice(&0u16.to_le_bytes()); // embellishment groove
    ptnh.extend_from_slice(&2u16.to_le_bytes()); // length measures 2 (avoid dummy skip)
    let mut pttn_payload = chunk(b"ptnh", &ptnh);
    pttn_payload.extend_from_slice(&pref);
    let pattern = list(b"pttn", &pttn_payload);

    let mut style_payload = Vec::new();
    style_payload.extend_from_slice(&chunk(b"styh", &styh));
    style_payload.extend_from_slice(&chunk(b"guid", &style_guid));
    style_payload.extend_from_slice(&unfo("TestStyle"));
    style_payload.extend_from_slice(&part_list);
    style_payload.extend_from_slice(&pattern);
    riff(b"DMST", &style_payload)
}

pub(crate) fn build_segment() -> Vec<u8> {
    let mut segh = Vec::new();
    segh.extend_from_slice(&0u32.to_le_bytes()); // repeats
    segh.extend_from_slice(&6144u32.to_le_bytes()); // length
    segh.extend_from_slice(&0u32.to_le_bytes());
    segh.extend_from_slice(&0u32.to_le_bytes());
    segh.extend_from_slice(&0u32.to_le_bytes());
    segh.extend_from_slice(&0u32.to_le_bytes());

    let mut tetr_item = Vec::new();
    tetr_item.extend_from_slice(&0u32.to_le_bytes());
    tetr_item.extend_from_slice(&0u32.to_le_bytes());
    tetr_item.extend_from_slice(&120.0f64.to_le_bytes());
    let mut tetr = Vec::new();
    tetr.extend_from_slice(&16u32.to_le_bytes());
    tetr.extend_from_slice(&tetr_item);

    let mut cmnd_item = Vec::new();
    cmnd_item.extend_from_slice(&0u32.to_le_bytes()); // time
    cmnd_item.extend_from_slice(&0u16.to_le_bytes()); // measure
    cmnd_item.push(0); // beat
    cmnd_item.push(0); // command Groove
    cmnd_item.push(1); // groove level
    cmnd_item.push(0); // groove range
    cmnd_item.push(0); // repeat random
    cmnd_item.push(0); // pad
    let mut cmnd = Vec::new();
    cmnd.extend_from_slice(&12u32.to_le_bytes());
    cmnd.extend_from_slice(&cmnd_item);

    let mut ref_chunks = Vec::new();
    let mut refh = Vec::new();
    refh.extend_from_slice(&guid(90));
    refh.extend_from_slice(&1u32.to_le_bytes());
    ref_chunks.extend_from_slice(&chunk(b"refh", &refh));
    ref_chunks.extend_from_slice(&chunk(b"guid", &guid(11)));
    ref_chunks.extend_from_slice(&chunk(b"name", &utf16z("TestStyle")));
    ref_chunks.extend_from_slice(&chunk(b"file", &utf16z("test.sty")));
    let dmrf = list(b"DMRF", &ref_chunks);
    let mut strf_payload = chunk(b"stmp", &0u32.to_le_bytes());
    strf_payload.extend_from_slice(&dmrf);
    let strf = list(b"strf", &strf_payload);
    let sttr = list(b"sttr", &strf);

    let band_chunk = build_dmbd_with_reference("TestBand", 0, "test.dls");
    let mut lbnd = chunk(b"bdih", &0u32.to_le_bytes());
    lbnd.extend_from_slice(&band_chunk);
    let lbdl = list(b"lbdl", &list(b"lbnd", &lbnd));
    let dmbt = riff(b"DMBT", &lbdl);

    let mut track_payload = chunk(b"trkh", &[0u8; 32]);
    track_payload.extend_from_slice(&chunk(b"tetr", &tetr));
    track_payload.extend_from_slice(&chunk(b"cmnd", &cmnd));
    track_payload.extend_from_slice(&sttr);
    track_payload.extend_from_slice(&dmbt);
    let dmtk = riff(b"DMTK", &track_payload);
    let trkl = list(b"trkl", &dmtk);

    let mut seg_payload = Vec::new();
    seg_payload.extend_from_slice(&chunk(b"segh", &segh));
    seg_payload.extend_from_slice(&chunk(b"guid", &guid(20)));
    seg_payload.extend_from_slice(&unfo("TestSeg"));
    seg_payload.extend_from_slice(&trkl);
    riff(b"DMSG", &seg_payload)
}

pub(crate) fn resolve_test_file(name: &str) -> Option<Vec<u8>> {
    match name.to_ascii_lowercase().as_str() {
        "test.sgt" => Some(build_segment()),
        "test.sty" => Some(build_style()),
        "test.dls" => Some(build_dls()),
        _ => None,
    }
}
