use crate::CrcDvbS2;

use super::{FlashStorage, Key, LsaError, RecordHeader, VariableU14};

/// Writer for Log Structured Array.
/// The following assumptions are made:
/// The implementation assumes NOR-style flash with the following characteristics:
/// 1. Data must be written in 256-byte pages.
/// 2. Data can be erased in 4096-byte sectors.
/// 3. Individual bytes allow NOR-style one-to-zero bit transitions.
#[allow(missing_debug_implementations)]
pub struct LsaWriter<F>
where
    F: FlashStorage,
{
    pub(crate) flash: F,
    /// The offset of the flash bank from the start of the flash memory.
    pub(crate) bank_start: usize,
}

impl<F> LsaWriter<F>
where
    F: FlashStorage,
{
    /// A flash page is the minimum writable unit.
    pub const PAGE_SIZE: usize = 256;

    /// A flash sector is the minimum erasable unit.
    pub const SECTOR_SIZE: usize = 4096;
    /// A flash sector is the minimum erasable unit.
    pub const SECTOR_SIZE_U32: u32 = 4096;

    /// Maximum size of a record's payload.
    pub const MAX_PAYLOAD_SIZE: usize = VariableU14::MAX_2_BYTE_VALUE as usize;

    /// Constructor.
    #[must_use]
    pub fn new(flash: F) -> Self {
        Self { flash, bank_start: 0 }
    }

    /// Set the `bank_start` of a newly constructed `LsaWriter`.
    #[must_use]
    pub fn with_bank(mut self, bank_start: usize) -> Self {
        self.bank_start = bank_start;
        self
    }
}

impl<F> LsaWriter<F>
where
    F: FlashStorage,
{
    /// # Errors
    pub fn write_page(&mut self, log_offset: usize, page_buffer: &[u8]) -> Result<(), LsaError> {
        self.flash.write_page(log_offset, page_buffer).map_err(|_| LsaError::FlashWriteError)
    }

    /// # Errors
    pub fn clear_live_bit(&mut self, log_offset: usize) -> Result<(), LsaError> {
        self.flash.clear_live_bit(log_offset).map_err(|_| LsaError::FlashWriteError)
    }

    /// # Errors
    pub fn erase_sector(&mut self, log_offset: usize) -> Result<(), LsaError> {
        self.flash.erase_sector(log_offset).map_err(|_| LsaError::FlashEraseError)
    }
    /// Read record.
    /// # Errors
    pub fn read_record(&self, key: u16) -> Result<Option<super::KlvRecord<'_>>, LsaError> {
        super::LsaReader::read_record_by_walking_log(self.flash.log(), key)
    }

    /// Delete the record(s) with the given key by clearing its live bit.
    /// Returns `Ok(Some(record_cursor))` if a record was found and deleted.
    /// Returns `Ok(None)` if there was no record with the given key.
    /// # Errors
    /// Returns error if there is an invalid key.
    pub fn delete_record(&mut self, key: u16) -> Result<Option<usize>, LsaError> {
        if !Key::is_valid(key) {
            return Err(LsaError::InvalidKey);
        }
        let key = key | Key::LIVE_BIT_MASK;
        let k_size = RecordHeader::key_size_unchecked(key);

        // Walk the flash looking for all live records with the given key.
        let mut read_cursor = 0;
        let mut first_deleted_cursor: Option<usize> = None;
        while read_cursor + k_size <= self.flash.log().len() {
            let (hdr_key, _k_size) =
                RecordHeader::key_decode(self.flash.log(), read_cursor).map_err(|_| LsaError::InvalidRecordKey)?;
            // Stop early if we hit unwritten padding at the end of the log
            if hdr_key == Key::ERASED_FLASH_WORD {
                break;
            }
            let hdr = RecordHeader::from_log_cursor(self.flash.log(), read_cursor)?;
            if hdr_key == key {
                // If we have found a record with the given key, then delete it by clearing its live bit.
                self.clear_live_bit(read_cursor)?;
                if first_deleted_cursor.is_none() {
                    first_deleted_cursor = Some(read_cursor);
                }
            }
            read_cursor = read_cursor
                .checked_add(hdr.k_size)
                .and_then(|cursor| cursor.checked_add(hdr.l_size))
                .and_then(|cursor| cursor.checked_add(hdr.payload_size))
                .ok_or(LsaError::OffsetOverflow)?;
            if read_cursor > self.flash.log().len() {
                return Err(LsaError::ReadPastEndOfLog);
            }
        }

        // Idempotent: None means there was nothing to delete.
        Ok(first_deleted_cursor)
    }

    /// Write a record with no CRC.
    /// # Errors
    pub fn write_record_no_crc(&mut self, key: u16, data: &[u8]) -> Result<Option<()>, LsaError> {
        self.write_record(key, data, false)
    }

    /// Write a record with a CRC.
    /// # Errors
    pub fn write_record_with_crc(&mut self, key: u16, data: &[u8]) -> Result<Option<()>, LsaError> {
        self.write_record(key, data, true)
    }

    /// Writes a record by writing to flash in sequential, 256-byte chunks.
    /// First if tries to find a record with the given key in the log.
    /// If this record is the same as the new record, then nothing is written.
    /// Otherwise the new record appended to the end of the log, and once that write has completed,
    /// the old record is deleted.
    /// Returns `Ok(Some(()))` if there was an existing record, `Ok(None)` if there was no previously existing record.
    /// # Errors
    /// Returns error if there is an invalid key.
    pub fn write_record(&mut self, key: u16, data: &[u8], with_crc: bool) -> Result<Option<()>, LsaError> {
        if !Key::is_valid(key) {
            return Err(LsaError::InvalidKey);
        }
        if data.len() > Self::MAX_PAYLOAD_SIZE {
            return Err(LsaError::PayloadTooLarge);
        }
        let key_live = key | Key::LIVE_BIT_MASK;

        let mut cursor = 0;
        let mut found_key_cursor: Option<usize> = None;

        // Parse the first record.
        // An erased flash region returns ERASED_FLASH_WORD.
        // Any genuine parsing error is propagated to the caller.
        let mut hdr = RecordHeader::from_log_cursor(self.flash.log(), cursor)?;

        // log::info!("hdr {0}, {1}, {2}", hdr.key, hdr.kl_size, hdr.payload_size);
        while hdr.key != Key::ERASED_FLASH_WORD {
            if hdr.key == key_live {
                // Check if the found record is the same as the one we want to write.
                // If it is, then we don't need to write it.
                let found_payload_offset = cursor
                    .checked_add(hdr.k_size)
                    .and_then(|v| v.checked_add(hdr.l_size))
                    .ok_or(LsaError::OffsetOverflow)?;

                let found_payload_end =
                    found_payload_offset.checked_add(hdr.payload_size).ok_or(LsaError::OffsetOverflow)?;

                if hdr.payload_size == data.len() && data == &self.flash.log()[found_payload_offset..found_payload_end]
                {
                    return Ok(Some(()));
                }

                // Otherwise save the cursor, so we can delete the record later.
                // after the new record has been successfully written.
                found_key_cursor = Some(cursor);
            }

            //log::info!("flash {0}, {1}, {2}, {3}", self.flash.log()[read_cursor],self.flash.log()[read_cursor+1],self.flash.log()[read_cursor+2],self.flash.log()[read_cursor+4]);
            //log::info!("hdr {0}, {1}, {2}", hdr.key, hdr.kl_size, hdr.payload_size);
            // Advance to the next record.
            cursor = cursor
                .checked_add(hdr.k_size)
                .and_then(|v| v.checked_add(hdr.l_size))
                .and_then(|v| v.checked_add(hdr.payload_size))
                .ok_or(LsaError::OffsetOverflow)?;
            if cursor > self.flash.log().len() {
                return Err(LsaError::ReadPastEndOfLog);
            }
            // Parse the next record.
            // Propagate errors rather than silently ignoring them.
            hdr = RecordHeader::from_log_cursor(self.flash.log(), cursor)?;

            log::info!("read_cursor {cursor}");
        }

        // Cursor now points to unwritten flash at the end of the log.
        log::info!("append_offset {cursor}");

        let record_size =
            RecordHeader::key_size_unchecked(key) + VariableU14::encoded_size_unchecked(data.len()) + data.len();
        if cursor + record_size > self.flash.log().len() {
            return Err(LsaError::FlashBankFull);
        }

        // Write the new record.
        self.flash_write_klv(cursor, key_live, data, with_crc)?;

        // Now we have written the new record, so we can safely delete the old one, if there was one.
        if let Some(found_key_cursor) = found_key_cursor {
            #[allow(clippy::cast_possible_truncation)]
            self.clear_live_bit(found_key_cursor)?;
            return Ok(Some(()));
        }
        Ok(None)
    }

    /// Return true if flash is overwritable with given value.
    /// That is no bits need to be flipped from 0 to 1.
    #[inline]
    #[must_use]
    pub fn is_flash_overwriteable(flash: &[u8], value: &[u8]) -> bool {
        flash.len() == value.len() && flash.iter().zip(value.iter()).all(|(&f, &v)| (f & v) == v)
    }

    /// # Errors
    fn flash_write_klv(&mut self, offset: usize, key: u16, data: &[u8], with_crc: bool) -> Result<(), LsaError> {
        let (key_bytes, k_size) = VariableU14::encode(key).map_err(|_| LsaError::WritePayloadLengthOutOfRange)?;
        if k_size == 1 {
            self.flash_write(offset, &[key_bytes[0]])?;
        } else {
            self.flash_write(offset, &[key_bytes[0], key_bytes[1]])?;
        }
        let mut offset = offset + k_size;

        #[allow(clippy::cast_possible_truncation)]
        let (mut len_bytes, l_size) =
            VariableU14::encode(data.len() as u16).map_err(|_| LsaError::WritePayloadLengthOutOfRange)?;

        if with_crc {
            len_bytes[0] |= VariableU14::RESERVED_FLAG_U8;
        }
        if l_size == 1 {
            self.flash_write(offset, &[len_bytes[0]])?;
        } else {
            self.flash_write(offset, &[len_bytes[0], len_bytes[1]])?;
        }
        offset += l_size;
        if with_crc {
            let crc = CrcDvbS2::calculate(data);
            self.flash_write(offset, &[crc])?;
            offset += 1;
        }
        self.flash_write(offset, data)
    }

    /// Write data to flash splitting it into 256 byte (`PAGE_SIZE`) chunks using `write_page_to_flash`.
    /// It accounts for the case where `data.len() > 256`.
    /// Note that offset can be any value, it does not have to be a multiple of 256.
    /// # Errors
    fn flash_write(&mut self, offset: usize, data: &[u8]) -> Result<(), LsaError> {
        const PAGE_SIZE: usize = 256;
        let mut page_buffer = [0u8; PAGE_SIZE];

        let mut pos = offset;
        let mut remaining = data;

        while !remaining.is_empty() {
            let page_index = pos / Self::PAGE_SIZE;
            let flash_offset = page_index * Self::PAGE_SIZE;

            // Get the existing contents of the page.
            page_buffer.copy_from_slice(&self.flash.log()[flash_offset..flash_offset + Self::PAGE_SIZE]);

            let page_offset = pos - flash_offset;
            let bytes_to_end_of_page = Self::PAGE_SIZE - page_offset;
            let bytes_to_write = remaining.len().min(bytes_to_end_of_page);

            // Modify only the requested bytes.
            page_buffer[page_offset..page_offset + bytes_to_write].copy_from_slice(&remaining[..bytes_to_write]);

            #[allow(clippy::cast_possible_truncation)]
            self.write_page(flash_offset, &page_buffer)?;

            pos += bytes_to_write;
            remaining = &remaining[bytes_to_write..];
        }

        Ok(())
    }
}

#[cfg(test)]
mod test_traits {
    //use super::*;
    fn _is_enum_err<T: Sized + Send + Sync + Unpin + Eq + PartialEq>() {}
    fn _is_full<T: Sized + Send + Sync + Unpin + Copy + Clone + Default + PartialEq>() {}
    fn _is_full_eq<T: Sized + Send + Sync + Unpin + Copy + Clone + Default + Eq + PartialEq>() {}

    #[test]
    fn normal_types() {}
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    const TEST_FLASH_SIZE: usize = 0x2_0000;
    use crate::flash_storage_std::{STD_PAGE_SIZE, StdFlash};

    use super::*;

    fn init_logging() {
        //let _ = env_logger::builder().is_test(true).try_init();
    }

    // =========================================================================
    // Flash write tests
    // =========================================================================

    #[test]
    fn write_within_single_page() {
        #[allow(clippy::large_stack_arrays)]
        let mut log = [0xFFu8; TEST_FLASH_SIZE];
        let flash = StdFlash::new(&mut log);
        let mut lsa_writer = LsaWriter::new(flash);

        let data = [0x11, 0x22, 0x33, 0x44];
        _ = lsa_writer.flash_write(100, &data);

        assert_eq!(data[0], log[100]);
        assert_eq!(data[1], log[101]);
        assert_eq!(data[2], log[102]);
        assert_eq!(data[3], log[103]);

        let mut result = [0u8; 4];
        result.copy_from_slice(&log[100..104]);
        assert_eq!(data, result);
    }
    #[test]
    fn write_exactly_one_page() {
        const PAGE_SIZE: usize = STD_PAGE_SIZE;

        #[allow(clippy::large_stack_arrays)]
        let mut log = [0xFFu8; TEST_FLASH_SIZE];
        let flash = StdFlash::new(&mut log);
        let mut lsa_writer = LsaWriter::new(flash);

        let data = [0x42; PAGE_SIZE];

        _ = lsa_writer.flash_write(0, &data);

        let mut result = [0u8; PAGE_SIZE];
        result.copy_from_slice(&log[..PAGE_SIZE]);
        assert_eq!(data, result);
    }
    #[test]
    fn write_across_page_boundary() {
        const LEN: usize = 16;
        let offset = 240;

        #[allow(clippy::large_stack_arrays)]
        let mut log = [0xFFu8; TEST_FLASH_SIZE];
        let flash = StdFlash::new(&mut log);
        let mut lsa_writer = LsaWriter::new(flash);

        // Starts 16 bytes before the end of page 0.
        let data = [0x42; LEN];

        _ = lsa_writer.flash_write(offset, &data);

        let mut result = [0u8; LEN];
        result.copy_from_slice(&log[offset..offset + LEN]);
        assert_eq!(data, result);
    }
    #[test]
    fn write_spanning_multiple_pages() {
        #[allow(clippy::large_stack_arrays)]
        let mut log = [0xFFu8; TEST_FLASH_SIZE];
        let flash = StdFlash::new(&mut log);
        let mut lsa_writer = LsaWriter::new(flash);

        let data = vec![0x42; 600];

        _ = lsa_writer.flash_write(100, &data);

        let mut result = [0u8; 600];
        result.copy_from_slice(&log[100..700]);
        assert_eq!(data, result);
    }

    #[test]
    fn preserves_bytes_outside_write() {
        #[allow(clippy::large_stack_arrays)]
        let mut log = [0xFFu8; TEST_FLASH_SIZE];

        // Put some existing data in the mock flash.
        log[90] = 0xAA;
        log[100] = 0xBB;
        log[110] = 0xCC;
        log[200] = 0xDD;

        let std_flash = StdFlash::new(&mut log);
        let mut lsa_writer = LsaWriter::new(std_flash);

        let data = [0x11, 0x22, 0x33];

        _ = lsa_writer.flash_write(100, &data);

        assert_eq!(log[90], 0xAA);
        assert_eq!(log[100], 0x11);
        assert_eq!(log[101], 0x22);
        assert_eq!(log[102], 0x33);
        assert_eq!(log[110], 0xCC);
        assert_eq!(log[200], 0xDD);
    }

    #[test]
    fn write_at_start_of_flash() {
        #[allow(clippy::large_stack_arrays)]
        let mut log = [0xFFu8; TEST_FLASH_SIZE];
        let flash = StdFlash::new(&mut log);
        let mut lsa_writer = LsaWriter::new(flash);

        let data = [1, 2, 3, 4];

        _ = lsa_writer.flash_write(0, &data);

        let mut result = [0u8; 4];
        result.copy_from_slice(&log[..4]);
        assert_eq!(data, result);
    }

    #[test]
    fn write_at_end_of_flash() {
        #[allow(clippy::large_stack_arrays)]
        let mut log = [0xFFu8; TEST_FLASH_SIZE];
        let flash = StdFlash::new(&mut log);
        let mut lsa_writer = LsaWriter::new(flash);

        let offset = TEST_FLASH_SIZE - 10;
        let data = [0x55; 10];

        _ = lsa_writer.flash_write(offset, &data);

        let mut result = [0u8; 10];
        result.copy_from_slice(&log[offset..TEST_FLASH_SIZE]);
        assert_eq!(data, result);
    }
    #[test]
    fn unaligned_write_preserves_entire_page() {
        #[allow(clippy::large_stack_arrays)]
        let mut log = [0xFFu8; TEST_FLASH_SIZE];

        #[allow(clippy::cast_possible_truncation)]
        for (i, item) in log.iter_mut().enumerate().take(STD_PAGE_SIZE) {
            *item = i as u8;
        }

        let flash = StdFlash::new(&mut log);
        let mut lsa_writer = LsaWriter::new(flash);

        let data = [
            0x24, // 0x64 -> 0x24
            0x01, // 0x65 -> 0x01
            0x02, // 0x66 -> 0x02
        ];

        _ = lsa_writer.flash_write(100, &data);

        let mut result = [0u8; STD_PAGE_SIZE];
        result.copy_from_slice(&log[..STD_PAGE_SIZE]);

        #[allow(clippy::cast_possible_truncation, trivial_numeric_casts)]
        for (i, _item) in result.iter().enumerate().take(STD_PAGE_SIZE) {
            //for i in 0..STD_PAGE_SIZE {
            let expected = match i {
                100 => 0x24,
                101 => 0x01,
                102 => 0x02,
                _ => i as u8,
            };

            assert_eq!(result[i], expected, "wrong byte at offset {i}");
        }
    }
    #[test]
    fn write_rejects_zero_to_one_transition() {
        #[allow(clippy::large_stack_arrays)]
        let mut log = [0xFFu8; TEST_FLASH_SIZE];

        log[100] = 0x00;

        let flash = StdFlash::new(&mut log);
        let mut lsa_writer = LsaWriter::new(flash);

        let result = lsa_writer.flash_write(100, &[0xFF]);

        assert!(result.is_err());

        // The flash must remain unchanged.
        assert_eq!(0, log[100]);
    }

    // =========================================================================
    // 1. HAPPY PATH TESTS
    // =========================================================================

    #[test]
    fn test_clear_live_bit() {
        #[allow(clippy::large_stack_arrays)]
        let mut log = [0xFFu8; TEST_FLASH_SIZE];
        let flash = StdFlash::new(&mut log);
        let mut lsa_writer = LsaWriter::new(flash);

        let result = lsa_writer.clear_live_bit(0);
        assert_eq!(result, Ok(()));
        let result = lsa_writer.clear_live_bit(254);
        assert_eq!(result, Ok(()));
        let result = lsa_writer.clear_live_bit(255);
        assert_eq!(result, Ok(()));
        let result = lsa_writer.clear_live_bit(256);
        assert_eq!(result, Ok(()));
        let result = lsa_writer.clear_live_bit(1023);
        assert_eq!(result, Ok(()));
        let result = lsa_writer.clear_live_bit(1024);
        assert_eq!(result, Ok(()));
        let result = lsa_writer.clear_live_bit(1025);
        assert_eq!(result, Ok(()));
        let result = lsa_writer.clear_live_bit(1026);
        assert_eq!(result, Ok(()));

        assert_eq!(0x7F, log[0]);
        assert_eq!(0x7F, log[254]);
        assert_eq!(0x7F, log[255]);
        assert_eq!(0x7F, log[256]);
        assert_eq!(0x7F, log[1023]);
        assert_eq!(0x7F, log[1024]);
        assert_eq!(0x7F, log[1025]);
        assert_eq!(0x7F, log[1026]);
    }
    #[test]
    fn append_should_pack_small_record_into_fresh_flash_correctly() {
        let data = b"hello";

        #[allow(clippy::large_stack_arrays)]
        let mut log = [0xFFu8; TEST_FLASH_SIZE];
        let flash = StdFlash::new(&mut log);
        let mut lsa_writer = LsaWriter::new(flash);

        let key = 0x0001;
        assert!(Key::is_valid(key));
        let result = RecordHeader::from_log_cursor(lsa_writer.flash.log(), 0);
        assert!(result.is_ok());
        if let Ok(hdr) = result {
            assert_eq!(hdr.key, Key::ERASED_FLASH_WORD);
            assert_eq!(hdr.payload_size, 0);
            assert_eq!(hdr.k_size, 2);
            assert_eq!(hdr.l_size, 1);
        }
        let result = lsa_writer.write_record_no_crc(key, data);

        assert_eq!(result, Ok(None));
        assert_eq!([0x81, 0x05, b'h', b'e', b'l', b'l', b'o'], log[0..7]);
        assert_eq!(u16::from_be_bytes([log[0], log[1]]), 0x8105);
        assert_eq!(log[1], 5);
        assert_eq!(&log[2..7], data);
    }

    #[test]
    fn append_should_support_large_payloads_crossing_multiple_page_boundaries() {
        // Create a payload larger than a single 256-byte flash page
        let data = &[0xAAu8; 300];

        #[allow(clippy::large_stack_arrays)]
        let mut log = [0xFFu8; TEST_FLASH_SIZE];
        let flash = StdFlash::new(&mut log);
        let mut lsa_writer = LsaWriter::new(flash);

        let result = lsa_writer.write_record_no_crc(0x0001, data);

        assert_eq!(result, Ok(None));
        assert_eq!(log[0..3], [0x81, 0x40, 0xEC]);

        #[allow(clippy::cast_possible_truncation)]
        let result = VariableU14::encode(data.len() as u16);
        assert!(result.is_ok());
        if let Ok(([bytes_0, bytes_1, ..], _size)) = result {
            assert_eq!(bytes_0, log[1]);
            assert_eq!(bytes_1, log[2]);
            assert_eq!(&log[3..303], &data[..]);
        }
    }

    // =========================================================================
    // 2. EDGE CASE TESTS
    // =========================================================================

    #[test]
    fn append_should_invalidate_old_duplicate_key_by_clearing_top_bit() {
        #[allow(clippy::large_stack_arrays)]
        let mut log = [0xFFu8; TEST_FLASH_SIZE];
        let flash = StdFlash::new(&mut log);
        let mut lsa_writer = LsaWriter::new(flash);

        let key = 0x000A;
        assert!(Key::is_valid(key));
        let result = lsa_writer.write_record_no_crc(key, b"version_1");
        assert_eq!(lsa_writer.flash.log()[0..7], [0x8A, 0x09, b'v', b'e', b'r', b's', b'i']);
        assert_eq!(result, Ok(None));

        let _result = lsa_writer.write_record_no_crc(key, b"2_version_updated");
        // Check the first record: The top bit must be flipped from 1 to 0 (0x8A -> 0x0A)
        assert_eq!(log[0..7], [0x0A, 9, b'v', b'e', b'r', b's', b'i']);
        assert_eq!(log[11..19], [0x8A, 17, b'2', b'_', b'v', b'e', b'r', b's']);

        // Check the second record: The new version is written safely with its live bit intact
        //let second_record_offset = 4 + b"version_1".len();
        //let new_key = u16::from_be_bytes([flash[second_record_offset], flash[second_record_offset + 1]]);
        //assert_eq!(new_key, 0x800A);
        //assert_eq!(new_key, 0x5f75); // Failed with this value
    }

    // =========================================================================
    // 3. FAILURE & ERROR HANDLING TESTS
    // =========================================================================

    #[test]
    fn append_should_fail_when_key_does_not_have_live_top_bit_set() {
        #[allow(clippy::large_stack_arrays)]
        let mut log = [0xFFu8; TEST_FLASH_SIZE];
        let flash = StdFlash::new(&mut log);
        let mut lsa_writer = LsaWriter::new(flash);

        let result = lsa_writer.write_record_no_crc(0x8001, b"error_test");

        assert_eq!(result, Err(LsaError::InvalidKey));
    }

    #[test]
    fn append_should_fail_with_bank_full_error_when_space_runs_out() {
        // Create a payload that will exceed the size of the 4096-byte sector
        let payload = [0x55u8; 8193];

        let mut log = [0xFFu8; 4096];
        let flash = StdFlash::new(&mut log);
        let mut lsa_writer = LsaWriter::new(flash);

        let result = lsa_writer.write_record_no_crc(0x0002, &payload);

        assert_eq!(result, Err(LsaError::FlashBankFull));
    }
    #[test]
    fn append_should_invalidate_old_duplicate_key_by_clearing_top_bit2() {
        init_logging();

        log::info!("Starting test");

        #[allow(clippy::large_stack_arrays)]
        let mut log = [0xFFu8; TEST_FLASH_SIZE];
        let flash = StdFlash::new(&mut log);
        let mut lsa_writer = LsaWriter::new(flash);

        let key: u16 = 0x000A;

        // 1. Append the first version of the record
        let payload_1 = b"vwxyz";

        let result_1 = lsa_writer.write_record_no_crc(key, payload_1);

        assert_eq!(result_1, Ok(None));
        assert_eq!(lsa_writer.flash.log()[0..7], [0x8A, 0x05, b'v', b'w', b'x', b'y', b'z']);
        assert_eq!(lsa_writer.flash.log()[7..16], [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);

        // Act: Append a second version of the exact same key
        let payload_2 = b"ABCDEF";
        let result_2 = lsa_writer.write_record_no_crc(key, payload_2);

        assert_eq!(result_2, Ok(Some(())));

        // Pull the final physical state of the flash chip to verify the bitwise changes
        assert_eq!(lsa_writer.flash.log()[0..7], [0x0A, 0x05, b'v', b'w', b'x', b'y', b'z']);

        assert_eq!(lsa_writer.flash.log()[7..16], [0x8A, 0x06, b'A', b'B', b'C', b'D', b'E', b'F', 0xFF]);

        // 3. Verify the First Record was invalidated in-place
        // The key at offset 0 should now have its top bit set to 0 (0x800A -> 0x000A)
        //let post_gc_old_key = u16::from_be_bytes([flash[0], flash[1]]);
        //assert_eq!(post_gc_old_key, 0x000A);
        //assert_eq!((post_gc_old_key & Key::LIVE_BIT_MASK), 0); // Verify it is explicitly dead

        // 4. Verify the Second Record was packed correctly after the first one
        // Offset calculation: 4 bytes (first header) + 9 bytes ("version_1" string payload) = 13
        /*let second_record_offset = 4 + payload_1.len();

        let post_gc_new_key = u16::from_be_bytes([flash[second_record_offset], flash[second_record_offset + 1]]);
        let post_gc_new_len =
            u16::from_be_bytes([flash[second_record_offset + 2], flash[second_record_offset + 3]]) as usize;

        // The new entry must retain its live bit status
        assert_eq!(post_gc_new_key, 0x800A);
        assert_eq!(post_gc_new_len, payload_2.len());

        // Ensure the new value string is written precisely behind its header
        let payload_start = second_record_offset + 4;
        assert_eq!(&flash[payload_start..payload_start + post_gc_new_len], payload_2);*/
    }

    #[test]
    fn find_record_should_skip_invalidated_record_and_return_latest_active_version() {
        init_logging();

        log::info!("Starting test");

        let key: u16 = 0x1234;

        #[allow(clippy::large_stack_arrays)]
        let mut log = [0xFFu8; TEST_FLASH_SIZE];
        let flash = StdFlash::new(&mut log);
        let mut lsa_writer = LsaWriter::new(flash);

        assert_eq!([0xff, 0xff], lsa_writer.flash.log()[0..2]);

        // 1. Append the first version of the data
        let payload1 = b"AB";
        let res1 = lsa_writer.write_record_no_crc(key, payload1);
        assert_eq!(Ok(None), res1);
        assert_eq!(lsa_writer.flash.log()[0..5], [0xD1, 0xF4, 0x02, b'A', b'B']);

        // 2. Append the second version of the same key (triggers the in-place bit flip on v1)
        let payload2 = b"XY";
        let res2 = lsa_writer.write_record_no_crc(key, payload2);
        assert_eq!(Ok(Some(())), res2);
        assert_eq!(lsa_writer.flash.log()[0..5], [0x51, 0xF4, 0x02, b'A', b'B']);
        assert_eq!(lsa_writer.flash.log()[5..10], [0xD1, 0xF4, 0x02, b'X', b'Y']);
        assert_eq!(lsa_writer.flash.log()[10..15], [0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);

        let search_result = lsa_writer.read_record(key);
        assert!(search_result.is_ok(), "\n**** The search loop failed or returned an error\n");
        if let Ok(record_option) = search_result {
            assert!(record_option.is_some(), "The record was completely missed by the reader");

            if let Some(found_record) = record_option {
                // 5. Verify the reader pulled the correct version
                // It should have safely skipped over the first entry at offset 0 because its top bit is 0,
                // and successfully retrieved the payload of the second entry.
                assert_eq!(found_record.key, key, "Returned an incorrect key identity");
                assert_eq!(2, found_record.value.len());
                assert_eq!(
                    found_record.value, payload2,
                    "Failed to skip the stale record! Returned version 1 data instead of version 2."
                );
            }
        }
    }

    #[test]
    fn write_record_propagates_invalid_header_error() {
        #[allow(clippy::large_stack_arrays)]
        let mut log = [0xFFu8; TEST_FLASH_SIZE];

        // Simulate a corrupted record header.
        log[0] = 0x00;
        log[1] = 0x00;

        let original_flash = log;

        let flash = StdFlash::new(&mut log);
        let mut writer = LsaWriter::new(flash);

        let result = writer.write_record_no_crc(0x0001, b"hello");

        // The malformed header must produce an error.
        assert!(result.is_err());

        // No flash contents should have been modified.
        assert_eq!(writer.flash.log(), &original_flash);
    }
}
