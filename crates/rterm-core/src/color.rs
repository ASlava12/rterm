//! Terminal colors: 16 named, 256-indexed, 24-bit truecolor.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Color {
    Default,
    Named(NamedColor),
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NamedColor {
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    BrightBlack,
    BrightRed,
    BrightGreen,
    BrightYellow,
    BrightBlue,
    BrightMagenta,
    BrightCyan,
    BrightWhite,
}

impl NamedColor {
    pub fn ansi_index(self) -> u8 {
        self as u8
    }
}

/// Factory default foreground RGB (xterm-ish neutral grey on dark
/// background).
///
/// Shared between this crate's OSC 111 / RIS reset paths in
/// `terminal.rs` and `rterm-render`'s `DEFAULT_THEME` palette so that
/// `printf '\e]111\a'` reliably reverts to whatever the renderer also
/// draws as "Default" — drift between the two used to be possible when
/// the constants were hand-duplicated in each crate.
pub const DEFAULT_FG: [u8; 3] = [220, 229, 239];

/// Factory default background RGB; see [`DEFAULT_FG`] for the
/// cross-crate linkage. The matching OSC 112 reset path lives in
/// `terminal.rs`.
pub const DEFAULT_BG: [u8; 3] = [17, 22, 32];

/// Built-in 16-colour palette (8 normal + 8 bright).
///
/// Used by `Terminal::new` to seed `named_palette`, by OSC 104 (reset
/// specific / all named entries) to revert, and by `rterm-render`'s
/// `DEFAULT_THEME`. Matches the xterm-ish defaults that legacy rterm
/// shipped — pinning the colours here keeps every consumer in
/// agreement.
pub const DEFAULT_NAMED_PALETTE: [[u8; 3]; 16] = [
    [11, 15, 23],
    [247, 126, 141],
    [104, 221, 193],
    [236, 193, 113],
    [123, 176, 255],
    [192, 154, 244],
    [105, 208, 235],
    [203, 214, 230],
    [118, 135, 159],
    [255, 157, 165],
    [144, 236, 204],
    [255, 218, 147],
    [160, 202, 255],
    [218, 181, 255],
    [157, 232, 249],
    [245, 249, 255],
];
