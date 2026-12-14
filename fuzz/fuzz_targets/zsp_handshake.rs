#![no_main]

use std::panic::{catch_unwind, AssertUnwindSafe};

use libfuzzer_sys::fuzz_target;
use zumic::zsp::{
    version::{is_hello_frame, Hello, ProtocolContext, ProtocolVersion, ServerCaps},
    ZspDecoder, ZspEncoder,
};

fuzz_target!(|data: &[u8]| {
    // Decode arbitrary bytes as a frame, then exercise HELLO parsing/negotiation.
    for version in [ProtocolVersion::V1, ProtocolVersion::V2] {
        let ctx = ProtocolContext::new(version, version.available_features());
        let mut decoder = ZspDecoder::with_context(ctx);
        let mut slice = data;
        let _ = catch_unwind(AssertUnwindSafe(|| {
            if let Ok(Some(frame)) = decoder.decode(&mut slice) {
                let _ = is_hello_frame(&frame);

                if let Ok(hello) = Hello::from_frame(&frame) {
                    let _ = ServerCaps::default().negotiate(hello);
                    let _ = ZspEncoder::encode_with(&frame, ctx);
                }
            }
        }));
    }

    // Legacy decoder path (pre-negotiation behavior).
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let mut decoder = ZspDecoder::new();
        let mut slice = data;

        if let Ok(Some(frame)) = decoder.decode(&mut slice) {
            let _ = Hello::from_frame(&frame);
        }
    }));
});
