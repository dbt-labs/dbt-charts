// Every expectation below is `images.py::get_image_size` on the same URI
// (Python 3.13), success or raised message alike.

fn b64(media_type: &str, data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = format!("data:{media_type};base64,");
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for k in 0..4 {
            if k <= chunk.len() {
                out.push(ALPHABET[((n >> (18 - 6 * k)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn size(url: &str) -> Option<(f64, f64)> {
    data_uri_image_size(url)
        .unwrap()
        .map(|s| (s.width, s.height))
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut data = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR".to_vec();
    data.extend(width.to_be_bytes());
    data.extend(height.to_be_bytes());
    data.extend(b"\x08\x06\x00\x00\x00");
    data
}

#[test]
fn raster_headers_decode_like_images_py() {
    assert_eq!(
        size(&b64("image/png", &png(300, 150))),
        Some((300.0, 150.0))
    );

    let mut gif = b"GIF89a".to_vec();
    gif.extend(40u16.to_le_bytes());
    gif.extend(20u16.to_le_bytes());
    gif.extend([0; 16]);
    assert_eq!(size(&b64("image/gif", &gif)), Some((40.0, 20.0)));

    // An APP0 segment is skipped by its length; SOF0 holds height then width.
    let mut jpeg = b"\xff\xd8\xff\xe0\x00\x10JFIF\x00".to_vec();
    jpeg.extend([0; 9]);
    jpeg.extend(b"\xff\xc0\x00\x11\x08\x00\x64\x00\xc8\x03");
    jpeg.extend([0; 10]);
    assert_eq!(size(&b64("image/jpeg", &jpeg)), Some((200.0, 100.0)));

    // A 0xFF fill byte advances one; SOF2 (progressive) is read too.
    let mut progressive = b"\xff\xd8\xff\xff\xc2\x00\x11\x08\x00\x07\x00\x09".to_vec();
    progressive.extend([0; 20]);
    assert_eq!(size(&b64("image/png", &progressive)), Some((9.0, 7.0)));

    // A byte that is not a marker prefix ends the scan unmeasured.
    let mut stray = b"\xff\xd8\x00".to_vec();
    stray.extend([0; 30]);
    assert_eq!(size(&b64("image/png", &stray)), None);

    let mut vp8 = b"RIFF\x00\x00\x00\x00WEBPVP8 ".to_vec();
    vp8.extend([0; 7]);
    vp8.extend(b"\x9d\x01\x2a");
    vp8.extend((0xC000u16 | 320).to_le_bytes());
    vp8.extend(240u16.to_le_bytes());
    assert_eq!(size(&b64("image/png", &vp8)), Some((320.0, 240.0)));

    let mut vp8l = b"RIFF\x00\x00\x00\x00WEBPVP8L\x00\x00\x00\x00".to_vec();
    vp8l.extend([0x2F, 0xFF, 0x7F, 0xFE, 0x03, 0, 0, 0, 0, 0]);
    assert_eq!(size(&b64("image/png", &vp8l)), Some((16384.0, 4090.0)));

    let mut vp8x = b"RIFF\x00\x00\x00\x00WEBPVP8X".to_vec();
    vp8x.extend([0; 8]);
    vp8x.extend(&639u32.to_le_bytes()[..3]);
    vp8x.extend(&479u32.to_le_bytes()[..3]);
    assert_eq!(size(&b64("image/png", &vp8x)), Some((640.0, 480.0)));

    // A bottom-up BMP stores a negative height.
    let mut bmp = b"BM".to_vec();
    bmp.extend([0; 16]);
    bmp.extend(64i32.to_le_bytes());
    bmp.extend((-32i32).to_le_bytes());
    bmp.extend([0; 4]);
    assert_eq!(size(&b64("image/bmp", &bmp)), Some((64.0, 32.0)));
}

#[test]
fn raster_bytes_are_sniffed_whatever_the_media_type_says() {
    let mut percent = String::from("data:image/png,");
    for byte in png(300, 150) {
        percent.push_str(&format!("%{byte:02X}"));
    }
    assert_eq!(size(&percent), Some((300.0, 150.0)));
    assert_eq!(size(&b64("text/plain", &png(3, 2))), Some((3.0, 2.0)));
    assert_eq!(size(&b64("image/png", b"\x89PNG")), None);
    assert_eq!(size(&b64("image/png", &[b'x'; 30])), None);
}

#[test]
fn corrupt_raster_headers_raise_like_images_py() {
    assert_eq!(
        data_uri_image_size(&b64("image/png", &png(0, 150))).unwrap_err(),
        "Image header declares a zero dimension (0x150)"
    );
    let mut short_bmp = b"BM".to_vec();
    short_bmp.extend([0; 16]);
    short_bmp.extend(64i32.to_le_bytes());
    short_bmp.extend([0, 0]);
    assert_eq!(
        data_uri_image_size(&b64("image/bmp", &short_bmp)).unwrap_err(),
        "unpack requires a buffer of 4 bytes"
    );
}

#[test]
fn svg_size_is_width_and_height_else_the_view_box() {
    let svg = |doc: &str| size(&b64("image/svg+xml", doc.as_bytes()));
    assert_eq!(
        size("data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='40px' height=' 20 '/>"),
        Some((40.0, 20.0))
    );
    assert_eq!(
        svg(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0,0  412 128"/>"#),
        Some((412.0, 128.0))
    );
    assert_eq!(svg(r#"<svg width="100%" height="50"/>"#), None);
    assert_eq!(
        svg(r#"<svg width="100%" height="50" viewBox="0 0 10 5"/>"#),
        Some((10.0, 5.0))
    );
    // `round()` ties to even.
    assert_eq!(svg(r#"<svg width="2.5" height="3.5"/>"#), Some((2.0, 4.0)));
    // A length that rounds to zero is unsized, so the view box answers.
    assert_eq!(
        svg(r#"<svg width="0.4" height="3" viewBox="0 0 8 4"/>"#),
        Some((8.0, 4.0))
    );
    assert_eq!(svg(r#"<svg viewBox="0 0 8px 4"/>"#), Some((8.0, 4.0)));
    assert_eq!(svg(r#"<svg viewBox="0 0 8"/>"#), None);
    assert_eq!(svg(r#"<svg width="1." height="3"/>"#), None);
    assert_eq!(
        svg(r#"<svg xmlns:x="u" x:width="9" width="4" height="2"/>"#),
        Some((4.0, 2.0))
    );
    assert_eq!(
        svg(
            r#"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd"><svg width="4" height="2"/>"#
        ),
        Some((4.0, 2.0))
    );
    assert_eq!(
        svg("\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\"?><svg width=\"6\" height=\"2\"/>"),
        Some((6.0, 2.0))
    );
    // An entity-declaring payload is declined unmeasured, never parsed.
    assert_eq!(
        svg(r#"<!DOCTYPE svg [<!ENTITY a "b">]><svg width="4" height="4"/>"#),
        None
    );
    assert_eq!(
        size("data:image/svg+xml,<svg width='4' height='2'><title>\u{e9}</title></svg>"),
        Some((4.0, 2.0))
    );
}

#[test]
fn svg_lengths_past_float_range_raise_like_round() {
    let doc = format!(r#"<svg width="{}" height="3"/>"#, "9".repeat(400));
    assert_eq!(
        data_uri_image_size(&b64("image/svg+xml", doc.as_bytes())).unwrap_err(),
        "cannot convert float infinity to integer"
    );
}

#[test]
fn malformed_svg_raises_the_message_expat_gives() {
    // Each message is `xml.etree.ElementTree`'s for the same payload.
    for (doc, message) in [
        ("<svg><g></svg>", "mismatched tag: line 1, column 10"),
        ("<svg>&foo;</svg>", "undefined entity: line 1, column 5"),
        ("<svg/><x/>", "junk after document element: line 1, column 6"),
        ("<svg></svg>junk", "junk after document element: line 1, column 11"),
        ("<svg>", "no element found: line 1, column 5"),
        ("<svg a=\"1\" a=\"2\"/>", "duplicate attribute: line 1, column 11"),
        ("<svg></g></svg>", "mismatched tag: line 1, column 7"),
        ("<svg><g/></g>", "mismatched tag: line 1, column 11"),
        ("<svg></svg ><x>", "junk after document element: line 1, column 12"),
        ("<svg></svg>\n<!-- c -->\n<x>", "junk after document element: line 3, column 0"),
        ("<?xml version=\"1.0\"?>", "no element found: line 1, column 21"),
        ("<a:svg/>", "unbound prefix: line 1, column 0"),
        ("<svg xmlns:a=\"u\"><a:b></svg>", "mismatched tag: line 1, column 24"),
        ("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg>\n  <g>\n</svg>", "mismatched tag: line 4, column 2"),
        ("<svg><g>", "no element found: line 1, column 8"),
        ("<svg>é&foo;</svg>", "undefined entity: line 1, column 6"),
        ("<svg>é<g></svg>", "mismatched tag: line 1, column 11"),
        ("<svg><a:b/></svg>", "unbound prefix: line 1, column 5"),
        ("<svg>\n<g>\n  <a:b/></g></svg>", "unbound prefix: line 3, column 2"),
        ("<svg><g a=\"é\" a=\"2\"/></svg>", "duplicate attribute: line 1, column 14"),
        ("<svg/>\n\n  <x/>", "junk after document element: line 3, column 2"),
        ("not an svg", "syntax error: line 1, column 0"),
        ("\n  junk", "syntax error: line 2, column 2"),
        ("", "no element found: line 1, column 0"),
        ("  \n ", "no element found: line 2, column 1"),
        ("<svg", "unclosed token: line 1, column 0"),
        ("<svg width=\"4\"", "unclosed token: line 1, column 0"),
        ("<svg>\n  <g>\n    <path d=\"M0 0\"", "unclosed token: line 3, column 4"),
        ("<svg>\n <g>\n    <path d=\"M>0", "unclosed token: line 3, column 4"),
        ("<svg>\n <g a=\"M&foo;0\"/>\n</svg>", "undefined entity: line 2, column 1"),
        ("<svg>\n <g a=\"-->&foo;\"/>\n</svg>", "undefined entity: line 2, column 1"),
        ("<svg/>a", "junk after document element: line 1, column 6"),
        ("<svg><!-- x</svg>", "unclosed token: line 1, column 5"),
        ("<?xml version=\"1.0\"?>\n<svg>\n <g/></g>\n</svg>", "mismatched tag: line 3, column 7"),
        ("<svg x:width=\"9\"/>", "unbound prefix: line 1, column 0"),
        ("<svg><g x:a=\"1\"/></svg>", "unbound prefix: line 1, column 5"),
        ("<svg a=\"1\" b=\"2\" a=\"3\"></svg>", "duplicate attribute: line 1, column 17"),
        ("<svg>\n  <g></h>\n</svg>", "mismatched tag: line 2, column 7"),
        ("<svg width=\"4\" height=\"4\">", "no element found: line 1, column 26"),
        ("<svg a=1/>", "not well-formed (invalid token): line 1, column 7"),
        ("<svg>&</svg>", "not well-formed (invalid token): line 1, column 6"),
        ("<svg/> a=\"1\"", "not well-formed (invalid token): line 1, column 8"),
        ("<svg><!x></svg>", "not well-formed (invalid token): line 1, column 7"),
        ("<svg>\u{1}</svg>", "not well-formed (invalid token): line 1, column 5"),
        ("<svg><</svg>", "not well-formed (invalid token): line 1, column 6"),
        ("<svg a=\"<\"/>", "not well-formed (invalid token): line 1, column 8"),
        ("<svg>]]></svg>", "not well-formed (invalid token): line 1, column 7"),
        ("<svg><1/></svg>", "not well-formed (invalid token): line 1, column 6"),
        ("<svg a='x'b=\"y\"/>", "not well-formed (invalid token): line 1, column 10"),
        ("<svg>&#xZZ;</svg>", "not well-formed (invalid token): line 1, column 8"),
        ("<svg>&#0;</svg>", "reference to invalid character number: line 1, column 5"),
        ("<svg\n  a=\"1\"\n  b=2/>", "not well-formed (invalid token): line 3, column 4"),
        ("<svg>&amp</svg>", "not well-formed (invalid token): line 1, column 9"),
        ("<svg a=\"1\"b=\"2\"/>", "not well-formed (invalid token): line 1, column 10"),
        ("<svg><?pi</svg>", "not well-formed (invalid token): line 1, column 9"),
        ("<svg></ svg>", "not well-formed (invalid token): line 1, column 7"),
        ("<svg a>", "not well-formed (invalid token): line 1, column 6"),
        ("<svg a=>", "not well-formed (invalid token): line 1, column 7"),
        ("<svg>&am:p;</svg>", "not well-formed (invalid token): line 1, column 8"),
        ("<svg a:b:c=\"1\"/>", "not well-formed (invalid token): line 1, column 8"),
        ("<:svg/>", "not well-formed (invalid token): line 1, column 1"),
        ("<svg xmlns:a=\"\"><a:b/></svg>", "must not undeclare prefix: line 1, column 0"),
        ("<svg xmlns:xml=\"u\"><a:b/></svg>", "reserved prefix (xml) must not be undeclared or bound to another namespace name: line 1, column 0"),
        ("<svg a=\"&foo;\" a=\"2\"/>", "undefined entity: line 1, column 0"),
        ("<svg><!-- a -- b", "not well-formed (invalid token): line 1, column 14"),
        ("<svg/>\n</svg>", "not well-formed (invalid token): line 2, column 1"),
        ("<svg><g/><", "unclosed token: line 1, column 9"),
        ("<svg></svg", "unclosed token: line 1, column 5"),
        ("<svg></svg ", "unclosed token: line 1, column 5"),
        ("<svg>&#12", "unclosed token: line 1, column 5"),
        ("<svg>&#x41;&#65;&lt;</svg", "unclosed token: line 1, column 20"),
        ("<svg><!-</svg>", "not well-formed (invalid token): line 1, column 8"),
        ("<!--", "unclosed token: line 1, column 0"),
        ("<!-- x --", "unclosed token: line 1, column 0"),
        ("<!-- a -- b -->", "not well-formed (invalid token): line 1, column 9"),
        ("<svg a=\"1\" a=\"2\" q:r=\"1\"/>", "duplicate attribute: line 1, column 11"),
        ("<svg q:r=\"1\" a=\"1\" a=\"2\"/>", "duplicate attribute: line 1, column 19"),
        ("<svg a=\"&foo;\"b=\"1\"/>", "not well-formed (invalid token): line 1, column 14"),
        ("<svg><g a=\"1\"\n<!-- a", "not well-formed (invalid token): line 2, column 0"),
        ("<svg width=\"4\" height=\"4\"><!--<=\"1\"><rect x--=\"e\"/></g>&amp;</svg>", "not well-formed (invalid token): line 1, column 45"),
        ("<?pi", "unclosed token: line 1, column 0"),
        ("<?1?>", "not well-formed (invalid token): line 1, column 2"),
        ("<?a:b c?><svg/>", "not well-formed (invalid token): line 1, column 3"),
        ("<?xml  version = \"1.0\" ?><svg a=\"1\" a=\"2\"/>", "duplicate attribute: line 1, column 36"),
        ("<svg>&#xD800;</svg>", "reference to invalid character number: line 1, column 5"),
        ("<svg xmlns:a=\"http://www.w3.org/2000/xmlns/\"/>", "prefix must not be bound to one of the reserved namespace names: line 1, column 0"),
        ("<!-- a --><svg><!-- b --></svg><!-- c -->x", "junk after document element: line 1, column 41"),
        ("<svg a=\"1\" a=\"2\" xmlns:a=\"\"/>", "duplicate attribute: line 1, column 11"),
        ("<svg xmlns:a=\"u\" xmlns:a=\"\"/>", "duplicate attribute: line 1, column 17"),
        ("<svg xmlns:q=\"http://www.w3.org/XML/1998/namespace\"/>", "prefix must not be bound to one of the reserved namespace names: line 1, column 0"),
        // A carriage return is one line break; a CDATA section, a document type declaration and an XML declaration are read as
        // expat reads them.
        ("<svg>\r\n</g></svg>", "mismatched tag: line 2, column 2"),
        ("<svg><![CDATA[<!--]]>", "no element found: line 1, column 21"),
        ("<svg><![CDATA[abc", "unclosed CDATA section: line 1, column 17"),
        ("<svg><![CDAT[a]]></svg>", "not well-formed (invalid token): line 1, column 12"),
        ("<![CDATA[a]]><svg/>", "syntax error: line 1, column 0"),
        ("<svg/><![CDATA[a]]>", "junk after document element: line 1, column 6"),
        ("<!DOCTYPE svg [<!-- x]><svg>", "unclosed token: line 1, column 15"),
        ("<svg/><?xml version=\"1.0\"?>", "junk after document element: line 1, column 6"),
        ("<?xml version=\"1.0\" standalone=\"maybe\"?><svg/>", "XML declaration not well-formed: line 1, column 32"),
        ("<!-- c --><?xml version=\"1.0\"?><svg/>", "XML or text declaration not at start of entity: line 1, column 10"),
        ("<?XML version=\"1.0\"?><svg/>", "not well-formed (invalid token): line 1, column 5"),
        ("<!DOCTYPE svg><!DOCTYPE svg><svg/>", "syntax error: line 1, column 14"),
        ("<!DOCTYPE svg SYSTEM a><svg/>", "syntax error: line 1, column 21"),
        ("<!DOCTYPE svg PUBLIC \"a b!\" \"x\"><svg>&foo;</svg>", "undefined entity &foo;: line 1, column 37"),
        ("<!DOCTYPE svg SYSTEM \"a\"><svg>&foo;</svg>", "undefined entity &foo;: line 1, column 30"),
        ("<!DOCTYPE svg [<![INCLUDE[]]>]><svg/>", "syntax error: line 1, column 15"),
        ("<!DOCTYPE svg [<!ATTLIST svg w CDATA \"<\">]><svg/>", "not well-formed (invalid token): line 1, column 38"),
        ("<!DOCTYPE svg [<!ATTLIST svg w CDATA \"&zz;\">]><svg/>", "undefined entity: line 1, column 37"),
        ("<!DOCTYPE svg [x]><svg/>", "not well-formed (invalid token): line 1, column 16"),
        ("{\"w\": 4}", "not well-formed (invalid token): line 1, column 0"),
        ("<svg xmlns:xmlns='u'/>", "reserved prefix (xmlns) must not be declared or undeclared: line 1, column 0"),
    ] {
        assert_eq!(
            data_uri_image_size(&b64("image/svg+xml", doc.as_bytes())).unwrap_err(),
            format!("Malformed XML in data:image/svg+xml URI: {message}"),
            "{doc:?}"
        );
    }
}

/// Documents expat reads that the size read must read the same way: an attribute default the DTD declares for the root, a CDATA
/// section, a prolog with a DOCTYPE, an XML declaration with an encoding, and a carriage return.
#[test]
fn exotic_svg_documents_are_read_as_expat_reads_them() {
    for (doc, size) in [
        (r#"<!DOCTYPE svg [<!ATTLIST svg width CDATA "9">]><svg height="2"/>"#, Some((9.0, 2.0))),
        (r#"<!DOCTYPE svg [<!ATTLIST svg width CDATA "9">]><svg width="4" height="2"/>"#, Some((4.0, 2.0))),
        (r#"<!DOCTYPE svg [<!ATTLIST svg width CDATA "&#52;" height CDATA #FIXED "2">]><svg/>"#, Some((4.0, 2.0))),
        (r#"<!DOCTYPE svg [<!ATTLIST sv width CDATA "9">]><svg height="2"/>"#, None),
        (r#"<!DOCTYPE svg [<!ELEMENT svg ANY><!NOTATION n SYSTEM "x"><?pi x?><!-- c -->]><svg width="4" height="2"/>"#, Some((4.0, 2.0))),
        (r#"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://x/y.dtd"><svg width="4" height="2"/>"#, Some((4.0, 2.0))),
        (r#"<svg width="4" height="2"><![CDATA[x<y]]></svg>"#, Some((4.0, 2.0))),
        ("<?xml version=\"1.1\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<svg width=\"4\"\r\n height=\"2\"/>", Some((4.0, 2.0))),
        ("<?xml version=\"1.x0\"?><svg/>", None),
        ("<svg w\u{e9}=\"1\" width=\"4\" height=\"2\"/>", Some((4.0, 2.0))),
    ] {
        let found = data_uri_image_size(&b64("image/svg+xml", doc.as_bytes())).unwrap().map(|size| (size.width, size.height));
        assert_eq!(found, size, "{doc:?}");
    }
}

/// A document is read in the encoding its first bytes show or its declaration names: a byte-order mark, UTF-16 either way round,
/// a single-byte encoding Python's codecs know; one it reads in more bytes raises `ValueError`, and a conflict with the bytes is
/// expat's own error.
#[test]
fn svg_in_other_encodings_is_read_as_expat_reads_it() {
    let utf16 = |text: &str, big: bool, mark: bool| -> Vec<u8> {
        let units = text.encode_utf16().flat_map(|unit| if big { unit.to_be_bytes() } else { unit.to_le_bytes() });
        let mut bytes: Vec<u8> = match (mark, big) {
            (true, true) => vec![0xFE, 0xFF],
            (true, false) => vec![0xFF, 0xFE],
            _ => Vec::new(),
        };
        bytes.extend(units);
        bytes
    };
    let svg = r#"<svg width="4" height="2"/>"#;
    let size = |bytes: &[u8]| data_uri_image_size(&b64("image/svg+xml", bytes)).map(|size| size.map(|size| (size.width, size.height)));
    for bytes in [
        [&[0xEF, 0xBB, 0xBF][..], svg.as_bytes()].concat(),
        utf16(svg, false, true),
        utf16(svg, true, true),
        utf16(svg, false, false),
        utf16(svg, true, false),
        utf16(&format!(r#"<?xml version="1.0" encoding="UTF-16"?>{svg}"#), false, true),
        format!(r#"<?xml version="1.0" encoding="windows-1252"?><svg width="4" height="2" a="{}"/>"#, "\u{20ac}").chars().map(|c| if c == '\u{20ac}' { 0x80 } else { c as u8 }).collect(),
        format!(r#"<?xml version="1.0" encoding="latin-1"?>{svg}"#).into_bytes(),
    ] {
        assert_eq!(size(&bytes), Ok(Some((4.0, 2.0))), "{bytes:?}");
    }
    let malformed = |message: &str| Err(format!("Malformed XML in data:image/svg+xml URI: {message}"));
    assert_eq!(size(&utf16(&format!(r#"<?xml version="1.0" encoding="utf-8"?>{svg}"#), false, true)), malformed("encoding specified in XML declaration is incorrect: line 1, column 31"));
    assert_eq!(size(format!(r#"<?xml version="1.0" encoding="utf-16"?>{svg}"#).as_bytes()), malformed("encoding specified in XML declaration is incorrect: line 1, column 30"));
    assert_eq!(size(format!(r#"<?xml version="1.0" encoding="US-ASCII"?><svg width="4" height="2" a="{}"/>"#, "\u{e9}").as_bytes()), malformed("not well-formed (invalid token): line 1, column 70"));
    assert_eq!(size(b"<svg a=\"\xff\"/>"), malformed("not well-formed (invalid token): line 1, column 8"));
    assert_eq!(size(b"<svg a=\"x\xc3"), malformed("partial character: line 1, column 0"));
    assert_eq!(size(format!(r#"<?xml version="1.0" encoding="shift_jis"?>{svg}"#).as_bytes()), Err("multi-byte encodings are not supported".to_string()));
    assert_eq!(size(format!(r#"<?xml version="1.0" encoding="utf_16"?>{svg}"#).as_bytes()), Err("multi-byte encodings are not supported".to_string()));
    assert_eq!(size(format!(r#"<?xml version="1.0" encoding="no-such"?>{svg}"#).as_bytes()), Err("unknown encoding: no-such".to_string()));
    assert_eq!(
        size(format!(r#"<?xml version="1.0" encoding="hex"?>{svg}"#).as_bytes()),
        Err("'hex' is not a text encoding; use codecs.decode() to handle arbitrary codecs".to_string())
    );
}

#[test]
fn header_parameters_are_trimmed_and_case_folded() {
    let payload = &b64("x", br#"<svg width="8" height="2"/>"#)["data:x;base64,".len()..];
    assert_eq!(
        size(&format!("data:IMAGE/SVG+XML ; Base64 ,{payload}")),
        Some((8.0, 2.0))
    );
    // Forgiving base64: a payload missing its padding decodes.
    assert_eq!(
        size(&format!(
            "data:image/svg+xml;base64,{}",
            payload.trim_end_matches('=')
        )),
        Some((8.0, 2.0))
    );
}

#[test]
fn malformed_payloads_raise_with_production_s_message() {
    let cases = [
        ("data:image/png;base64", "Malformed data: URI \u{2014} no ',' separating header from payload"),
        ("data:image/png;base64,QQ=\n=", "Malformed base64 payload in data:image/png URI: Only base64 data is allowed"),
        ("data:image/png;base64,=QQ=", "Malformed base64 payload in data:image/png URI: Leading padding not allowed"),
        (
            "data:image/png;base64,Q",
            "Malformed base64 payload in data:image/png URI: Invalid base64-encoded string: number of data characters (1) cannot be 1 more than a multiple of 4",
        ),
        ("data:image/png;base64,QQ==QQ==", "Malformed base64 payload in data:image/png URI: Excess data after padding"),
        ("data:image/png;base64,QQ=Q", "Malformed base64 payload in data:image/png URI: Discontinuous padding not allowed"),
        ("data:image/png;base64,QUJD=", "Malformed base64 payload in data:image/png URI: Excess padding not allowed"),
        ("data:image/png;base64,QQ\u{e9}=", "string argument should contain only ASCII characters"),
    ];
    for (url, want) in cases {
        assert_eq!(data_uri_image_size(url).unwrap_err(), want, "{url:?}");
    }
}

#[test]
fn test_data_uri_size_of_text_that_is_not_a_data_uri_is_malformed_not_a_panic() {
    // The renderer calls this only after `is_data_uri`; a url that is not one
    // (byte 5 inside a character, or too short) is refused, where Python
    // slicing by character would read on.
    for url in ["", "data", "dat\u{e9}x", "data\u{e9},x"] {
        assert_eq!(
            data_uri_image_size(url).unwrap_err(),
            "Malformed data: URI \u{2014} no ',' separating header from payload",
            "{url:?}"
        );
    }
}

#[test]
fn every_prefix_of_a_raster_header_is_read_or_refused_never_a_panic() {
    let mut jpeg = b"\xff\xd8\xff\xe0\xff\xff".to_vec();
    jpeg.extend([0; 40]);
    let mut webp = b"RIFF\x00\x00\x00\x00WEBPVP8X".to_vec();
    webp.extend([0; 24]);
    let mut gif = b"GIF89a".to_vec();
    gif.extend([0; 20]);
    let mut bmp = b"BM".to_vec();
    bmp.extend([0; 30]);
    for header in [png(7, 9), jpeg, webp, gif, bmp] {
        for end in 0..=header.len() {
            let _ = data_uri_image_size(&b64("image/png", &header[..end]));
        }
    }
}
