//! JPEG encoding of 8-bit RGB through libjpeg-turbo, at a quality and a chroma subsampling,
//! one compressor per thread, reused.
//!
//! P1.00 made this skeleton; P1.05 fills it. It has no entry point: the stock nodes and the
//! capture workflow use it for their own work (plan §4.2).
