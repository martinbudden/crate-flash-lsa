#![doc = include_str!("../README.md")]
#![cfg_attr(all(not(test), not(feature = "std")), no_std)]
#![cfg_attr(not(feature = "std"), no_main)]
#![deny(clippy::unwrap_used)]
#![deny(clippy::expect_used)]
#![deny(clippy::panic)]
#![deny(missing_docs)]
#![deny(
    missing_copy_implementations,
    missing_debug_implementations,
    trivial_casts,
    trivial_numeric_casts,
    unused_must_use,
    unused_extern_crates,
    unused_import_braces,
    unused_qualifications,
    unused_results
)]
#![warn(unused_results)]
#![warn(clippy::pedantic, clippy::doc_paragraphs_missing_punctuation)]

mod lsa_crc_dvb_s2;
mod lsa_garbage_collector;
mod lsa_key;
mod lsa_reader;
mod lsa_writer;
//mod lsa_writer_hardware_dependent;
mod flash_storage;
mod flash_storage_mock;
mod flash_storage_rp;
mod variable_u14;

pub use flash_storage::FlashStorage;
#[cfg(feature = "std")]
pub use flash_storage_mock::{MockFlash, PAGE_SIZE, SECTOR_SIZE};
#[cfg(feature = "rp")]
pub use flash_storage_rp::{PAGE_SIZE, RpFlash, SECTOR_SIZE};

pub use lsa_crc_dvb_s2::CrcDvbS2;
pub use lsa_key::{Key, RecordHeader};
pub use lsa_reader::{KlvRecord, LsaError, LsaReader};
pub use lsa_writer::LsaWriter;
pub use variable_u14::{VariableU14, VariableU14Error};
