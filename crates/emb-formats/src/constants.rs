//! Command constants and command word packing
//! (port of pystitch `EmbConstant.py` and `EmbFunctions.py`).
//!
//! A command word is `command | thread << 8 | needle << 16 | order << 24`
//! where thread/needle/order are stored +1 (0 = "not given").

pub const COMMAND_MASK: u32 = 0x0000_00FF;
pub const THREAD_MASK: u32 = 0x0000_FF00;
pub const NEEDLE_MASK: u32 = 0x00FF_0000;
pub const ORDER_MASK: u32 = 0xFF00_0000;
pub const FLAGS_MASK: u32 = 0x0000_FF00;

// pystitch NO_COMMAND is -1; masked with COMMAND_MASK it can never be seen by
// the encoder, so it is represented here by the full word.
pub const NO_COMMAND: u32 = 0xFFFF_FFFF;
pub const STITCH: u32 = 0;
pub const JUMP: u32 = 1;
pub const TRIM: u32 = 2;
pub const STOP: u32 = 3;
pub const END: u32 = 4;
pub const COLOR_CHANGE: u32 = 5;
pub const NEEDLE_SET: u32 = 9;
pub const SEQUIN_MODE: u32 = 6;
pub const SEQUIN_EJECT: u32 = 7;
pub const SLOW: u32 = 0xB;
pub const FAST: u32 = 0xC;

pub const SET_CHANGE_SEQUENCE: u32 = 0x10;

pub const SEW_TO: u32 = 0xB0;
pub const NEEDLE_AT: u32 = 0xB1;

pub const STITCH_BREAK: u32 = 0xE0;
pub const SEQUENCE_BREAK: u32 = 0xE1;
pub const COLOR_BREAK: u32 = 0xE2;

pub const TIE_ON: u32 = 0xE4;
pub const TIE_OFF: u32 = 0xE5;
pub const FRAME_EJECT: u32 = 0xE9;

pub const MATRIX_TRANSLATE: u32 = 0xC0;
pub const MATRIX_SCALE_ORIGIN: u32 = 0xC1;
pub const MATRIX_ROTATE_ORIGIN: u32 = 0xC2;
pub const MATRIX_SCALE: u32 = 0xC4;
pub const MATRIX_ROTATE: u32 = 0xC5;
pub const MATRIX_RESET: u32 = 0xC3;

pub const OPTION_MAX_STITCH_LENGTH: u32 = 0xD5;
pub const OPTION_MAX_JUMP_LENGTH: u32 = 0xD6;
pub const OPTION_EXPLICIT_TRIM: u32 = 0xD7;
pub const OPTION_IMPLICIT_TRIM: u32 = 0xD8;

pub const CONTINGENCY_TIE_ON_NONE: u32 = 0xD3;
pub const CONTINGENCY_TIE_ON_THREE_SMALL: u32 = 0xD1;

pub const CONTINGENCY_TIE_OFF_NONE: u32 = 0xD4;
pub const CONTINGENCY_TIE_OFF_THREE_SMALL: u32 = 0xD2;

pub const CONTINGENCY_LONG_STITCH_NONE: u32 = 0xF0;
pub const CONTINGENCY_LONG_STITCH_JUMP_NEEDLE: u32 = 0xF1;
pub const CONTINGENCY_LONG_STITCH_SEW_TO: u32 = 0xF2;

pub const CONTINGENCY_SEQUIN_UTILIZE: u32 = 0xF5;
pub const CONTINGENCY_SEQUIN_JUMP: u32 = 0xF6;
pub const CONTINGENCY_SEQUIN_STITCH: u32 = 0xF7;
pub const CONTINGENCY_SEQUIN_REMOVE: u32 = 0xF8;

pub const ALTERNATIVE: u32 = 0x100;

/// `encode_thread_change`.
pub fn encode_thread_change(command: u32, thread: Option<u32>, needle: Option<u32>, order: Option<u32>) -> u32 {
    let enc = |v: Option<u32>| match v {
        None => 0,
        Some(v) => (v & 0xFF) + 1,
    };
    let (thread, needle, order) = (enc(thread), enc(needle), enc(order));
    // Python ints do not overflow: 0xFF + 1 spills into the next field. Keep
    // that for thread/needle; the order field would exceed 32 bits and is
    // wrapped here.
    (command & COMMAND_MASK)
        .wrapping_add(order.wrapping_shl(24))
        .wrapping_add(needle << 16)
        .wrapping_add(thread << 8)
}

/// `decode_embroidery_command`: (command, thread, needle, order).
pub fn decode_embroidery_command(command: u32) -> (u32, Option<u32>, Option<u32>, Option<u32>) {
    let dec = |v: u32| if v == 0 { None } else { Some(v - 1) };
    (
        command & COMMAND_MASK,
        dec((command & THREAD_MASK) >> 8),
        dec((command & NEEDLE_MASK) >> 16),
        dec((command & ORDER_MASK) >> 24),
    )
}

/// `get_common_name_dictionary()[command]`.
pub fn command_name(command: u32) -> Option<&'static str> {
    Some(match command {
        // NO_COMMAND (-1) is a key of the Python dictionary but cannot be
        // produced from a masked command.
        STITCH => "STITCH",
        JUMP => "JUMP",
        TRIM => "TRIM",
        STOP => "STOP",
        END => "END",
        SLOW => "SLOW",
        FAST => "FAST",
        COLOR_CHANGE => "COLOR_CHANGE",
        NEEDLE_SET => "NEEDLE_SET",
        SET_CHANGE_SEQUENCE => "SET_CHANGE_SEQUENCE",
        SEQUIN_MODE => "SEQUIN_MODE",
        SEQUIN_EJECT => "SEQUIN_EJECT",
        SEW_TO => "SEW_TO",
        NEEDLE_AT => "NEEDLE_AT",
        STITCH_BREAK => "STITCH_BREAK",
        SEQUENCE_BREAK => "SEQUENCE_BREAK",
        COLOR_BREAK => "COLOR_BREAK",
        TIE_ON => "TIE_ON",
        TIE_OFF => "TIE_OFF",
        FRAME_EJECT => "FRAME_EJECT",
        MATRIX_TRANSLATE => "MATRIX_TRANSLATE",
        MATRIX_SCALE => "MATRIX_SCALE",
        MATRIX_ROTATE => "MATRIX_ROTATE",
        MATRIX_SCALE_ORIGIN => "MATRIX_SCALE_ORIGIN",
        MATRIX_ROTATE_ORIGIN => "MATRIX_ROTATE_ORIGIN",
        MATRIX_RESET => "MATRIX_RESET",
        CONTINGENCY_TIE_ON_THREE_SMALL => "CONTINGENCY_TIE_ON_THREE_SMALL",
        CONTINGENCY_TIE_OFF_THREE_SMALL => "CONTINGENCY_TIE_OFF_THREE_SMALL",
        CONTINGENCY_TIE_ON_NONE => "CONTINGENCY_TIE_ON_NONE",
        CONTINGENCY_TIE_OFF_NONE => "CONTINGENCY_TIE_OFF_NONE",
        OPTION_MAX_STITCH_LENGTH => "OPTION_MAX_STITCH_LENGTH",
        OPTION_MAX_JUMP_LENGTH => "OPTION_MAX_JUMP_LENGTH",
        OPTION_IMPLICIT_TRIM => "OPTION_IMPLICIT_TRIM",
        OPTION_EXPLICIT_TRIM => "OPTION_EXPLICIT_TRIM",
        CONTINGENCY_LONG_STITCH_NONE => "CONTINGENCY_LONG_STITCH_NONE",
        CONTINGENCY_LONG_STITCH_JUMP_NEEDLE => "CONTINGENCY_LONG_STITCH_JUMP_NEEDLE",
        CONTINGENCY_LONG_STITCH_SEW_TO => "CONTINGENCY_LONG_STITCH_SEW_TO",
        _ => return None,
    })
}
