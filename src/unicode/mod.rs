//! Unicode facts the model needs, from tables generated from
//! Python's unicodedata (Unicode 15.0.0): letters, marks, case,
//! decomposition, direction.

pub mod props;
pub mod tables;

pub use props::{
    case_fold, combining_class, compose_nfc, decompose_char, decompose_nfkd, first_strong_rtl,
    is_alphanumeric, is_cjk, is_letter, is_mark, is_number, is_strong_ltr, is_strong_rtl,
    to_lowercase, to_uppercase,
};
