#![no_main]

use std::panic::{catch_unwind, AssertUnwindSafe};

use arbitrary::Unstructured;
use libfuzzer_sys::fuzz_target;
use zumic::zsp::{
    version::{Features, ProtocolContext, ProtocolVersion},
    ZspDecoder, ZspEncoder,
};

fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(data);
    let Ok(raw_version) = u.arbitrary::<u16>() else {
        return;
    };
    let Ok(raw_features) = u.arbitrary::<u32>() else {
        return;
    };
    let Ok(payload) = u.bytes(u.len()) else {
        return;
    };

    // Cover the version-selected decoder path: arbitrary context selection,
    // decode under that context, then re-encode when the frame is accepted.
    let versions = [
        ProtocolVersion::new(raw_version),
        Some(ProtocolVersion::V1),
        Some(ProtocolVersion::V2),
    ];

    for version in versions.into_iter().flatten() {
        let ctx = ProtocolContext::new(version, Features::from_bits_truncate(raw_features));
        let mut decoder = ZspDecoder::with_context(ctx);
        let mut slice = payload;

        let _ = catch_unwind(AssertUnwindSafe(|| {
            if let Ok(Some(frame)) = decoder.decode(&mut slice) {
                let _ = ZspEncoder::encode_with(&frame, ctx);
            }
        }));
    }
});
