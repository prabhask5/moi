//! The QR code moi draws for an address to scan (`src/qr.rs`): its shape, and one whole code pinned as
//! text. The pinned code and one of every size were read back with a real decoder (zbar) when this was
//! written; `MOI_QR_PBM=<dir>` writes them as images to do that again.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use cestmoi::qr;

const ADDRESS: &str = "https://ntfy.sh/moi-abcdefghijkmnpqrstuvwxyz";

#[test]
fn a_code_has_the_size_of_its_version_and_the_three_finder_patterns() {
    for (text, size) in [("moi", 21), (ADDRESS, 29), (&"x".repeat(230), 53)] {
        let code = qr::encode(text).unwrap();
        assert_eq!(code.size, size, "{text}");
        // a finder pattern: dark corners of the 7×7 square, light ring inside, dark centre
        for (x, y) in [(0, 0), (size - 7, 0), (0, size - 7)] {
            assert!(code.dark(x, y) && code.dark(x + 6, y + 6) && !code.dark(x + 1, y + 1) && code.dark(x + 3, y + 3));
        }
        // the timing pattern alternates, and the one module that is always dark is
        assert!(code.dark(8, 6) && !code.dark(9, 6) && code.dark(6, 8) && !code.dark(6, 9));
        assert!(code.dark(8, size - 8));
    }
    assert!(qr::encode(&"x".repeat(231)).is_none(), "longer than moi ever shows");
}

#[test]
fn the_code_for_a_terminal_is_the_one_a_decoder_read() {
    let code = qr::encode(ADDRESS).unwrap();
    let drawn = qr::terminal(&code);
    // two modules a line, a margin of two around
    assert_eq!(drawn.lines().count(), (code.size + 4).div_ceil(2));
    assert!(drawn.lines().all(|line| line.chars().count() == code.size + 4));
    let golden = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected/qr/ntfy.txt");
    common::assert_golden(&golden, &drawn);
}

/// In colour: the same modules, each said by a colour and never left to the terminal's own.
#[test]
fn the_code_in_colour_is_the_same_code() {
    let code = qr::encode(ADDRESS).unwrap();
    let mut plain = String::new();
    for line in qr::coloured(&code).lines() {
        let (mut upper, mut lower) = (None, None);
        for part in line.split("\x1b[").skip(1) {
            let (colours, text) = part.split_once('m').unwrap();
            if let Some((fore, back)) = colours.split_once(";48;5;") {
                (upper, lower) = (Some(back == "231"), Some(fore == "38;5;231"));
            }
            for c in text.chars() {
                assert_eq!(c == ' ', upper == lower, "a space shows the background alone");
                plain.push(match (upper.unwrap(), lower.unwrap()) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                });
            }
        }
        assert!(line.ends_with("\x1b[0m"), "the colours end with the line");
        plain.push('\n');
    }
    assert_eq!(plain, qr::terminal(&code));
}

/// Not a check: writes one image of every size for a decoder (`zbarimg`), when asked to.
#[test]
fn images_for_a_decoder() {
    let Some(dir) = std::env::var_os("MOI_QR_PBM") else { return };
    for length in [3, 20, 40, 44, 60, 90, 120, 150, 190, 230] {
        let text: String = ADDRESS.chars().cycle().take(length).collect();
        let code = qr::encode(&text).unwrap();
        let (scale, margin) = (6, 4);
        let side = (code.size + 2 * margin) * scale;
        let mut image = format!("P1\n{side} {side}\n");
        for y in 0..side {
            for x in 0..side {
                let (mx, my) = (x / scale, y / scale);
                let inside = mx >= margin && my >= margin && mx < margin + code.size && my < margin + code.size;
                image.push(if inside && code.dark(mx - margin, my - margin) { '1' } else { '0' });
                image.push(if x + 1 == side { '\n' } else { ' ' });
            }
        }
        std::fs::write(std::path::Path::new(&dir).join(format!("{length}.pbm")), image).unwrap();
        std::fs::write(std::path::Path::new(&dir).join(format!("{length}.txt")), text).unwrap();
    }
}
