//! Unicode facts the model needs, from generated tables (see
//! `tools/gen_unicode.py`): letters, marks, case, decomposition, direction.

pub mod props;
pub mod tables;

pub use props::{
    case_fold, combining_class, compose_nfc, decompose_char, decompose_nfkd, first_strong_rtl,
    is_alphanumeric, is_cjk, is_letter, is_mark, is_number, is_strong_ltr, is_strong_rtl,
    to_lowercase, to_uppercase,
};
