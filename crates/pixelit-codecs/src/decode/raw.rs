//! Camera RAW decoding with rawler: demosaic, white balance and sRGB conversion.

use pixelit_core::{Error, Media, Result};
use rawler::decoders::RawDecodeParams;
use rawler::imgop::develop::RawDevelop;
use rawler::rawsource::RawSource;

use super::generic::from_dynamic;
use super::{bad, Loaded};
use crate::info::DecodeOptions;
use crate::metadata::Metadata;

pub(super) fn decode(bytes: &[u8], options: &DecodeOptions) -> Result<Loaded> {
    // A JPEG whose APP1 marker does not parse makes rawler repeat that marker
    // forever. A camera RAW is not a JPEG, so such bytes are refused here.
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Err(Error::new("badFile"));
    }
    let source = RawSource::new_from_slice(bytes);
    let decoder = rawler::get_decoder(&source).map_err(bad)?;
    let raw = decoder
        .raw_image(&source, &RawDecodeParams::default(), false)
        .map_err(bad)?;
    let width = u32::try_from(raw.width).map_err(|_| Error::new("tooLarge"))?;
    let height = u32::try_from(raw.height).map_err(|_| Error::new("tooLarge"))?;
    options.limits.check_size(width, height)?;
    let stored = raw.orientation.to_u16();

    let developed = RawDevelop::default()
        .develop_intermediate(&raw)
        .map_err(bad)?
        .to_dynamic_image()
        .ok_or_else(|| Error::new("badFile"))?;
    let (image, bits) = from_dynamic(developed)?;
    let image = if (2..=8).contains(&stored) {
        pixelit_core::ops::geometry::apply_orientation(image, stored)
    } else {
        image
    };
    Ok(Loaded {
        media: Media::Still(image),
        bits,
        metadata: Metadata::default(),
        orientation: 1,
        pages: 0,
    })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn a_clipped_jpeg_does_not_stall_the_raw_decoder() {
        let bytes = [
            0xff, 0xd8, 0xff, 0xe1, 0x0a, 0x3a, 0x55, 0x03, 0xff, 0x0a, 0x3a, 0x55, 0xff, 0xfd,
        ];
        let started = Instant::now();
        let error = match decode(&bytes, &DecodeOptions::default()) {
            Err(error) => error,
            Ok(_) => panic!("a clipped JPEG is not a camera raw file"),
        };
        assert_eq!(error.code, "badFile");
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}
