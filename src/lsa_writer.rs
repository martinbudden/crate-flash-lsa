use crate::CrcDvbS2;

use super::{FlashStorage, Key, LsaError, RecordHeader, VariableU14};

/// Writer for Log Structured Array.
/// The following assumptions are made:
/// The implementation assumes NOR-style flash with the following characteristics:
/// 1. Data must be written in `PAGE_SIZE` pages.
/// 2. Data can be erased in `SECTOR_SIZE` sectors.
/// 3. Individual bytes allow NOR-style one-to-zero bit transitions.
#[allow(missing_debug_implementations)]
pub struct LsaWriter<F, const PAGE_SIZE: usize>
where
    F: FlashStorage,
{
    pub(crate) flash_storage: F,
}

impl<F, const PAGE_SIZE: usize> LsaWriter<F, PAGE_SIZE>
where
    F: FlashStorage,
{
    /// A flash sector is the minimum erasable unit.
    pub const SECTOR_SIZE: usize = F::SECTOR_SIZE;

    /// Maximum size of a record's payload.
    pub const MAX_PAYLOAD_SIZE: usize = VariableU14::MAX_2_BYTE_VALUE as usize;

    /// Constructor.
    #[must_use]
    pub fn new(flash_storage: F) -> Self {
        Self { flash_storage }
    }
}

impl<F, const PAGE_SIZE: usize> LsaWriter<F, PAGE_SIZE>
where
    F: FlashStorage,
{
    /// # Errors
    pub fn write_page(&mut self, log_offset: usize, page_buffer: &[u8]) -> Result<(), LsaError> {
        self.flash_storage.write_page(log_offset, page_buffer).map_err(|_| LsaError::FlashWriteError)
    }

    /// # Errors
    pub fn clear_live_bit(&mut self, log_offset: usize) -> Result<(), LsaError> {
        self.flash_storage.clear_live_bit(log_offset).map_err(|_| LsaError::FlashWriteError)
    }

    /// # Errors
    pub fn erase_sector(&mut self, log_offset: usize) -> Result<(), LsaError> {
        self.flash_storage.erase_sector(log_offset).map_err(|_| LsaError::FlashEraseError)
    }
    /// Read record.
    /// # Errors
    pub fn read_record(&self, key: u16) -> Result<Option<super::KlvRecord<'_>>, LsaError> {
        super::LsaReader::read_record_by_walking_log(self.flash_storage.log(), key)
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
        while read_cursor + k_size <= self.flash_storage.capacity() {
            let (hdr_key, _k_size) = RecordHeader::key_decode(self.flash_storage.log(), read_cursor)
                .map_err(|_| LsaError::InvalidRecordKey)?;
            // Stop early if we hit erased flash at the end of the log
            if hdr_key == Key::ERASED_FLASH_WORD {
                break;
            }
            let hdr = RecordHeader::from_log_cursor(self.flash_storage.log(), read_cursor)?;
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
                .and_then(|cursor| cursor.checked_add(hdr.payload_data_size))
                .ok_or(LsaError::OffsetOverflow)?;
            if read_cursor > self.flash_storage.capacity() {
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

    /// Writes a record by writing to flash in sequential, `PAGE_SIZE` chunks.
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
        let mut hdr = RecordHeader::from_log_cursor(self.flash_storage.log(), cursor)?;

        // log::info!("hdr {0}, {1}, {2}", hdr.key, hdr.kl_size, hdr.payload_size);
        while hdr.key != Key::ERASED_FLASH_WORD {
            if hdr.key == key_live {
                // Check if the found payload data (excluding the CRC byte) is the same as the data we want to write.
                // If it is, then we don't need to write it.
                let found_payload_data_start = cursor
                    .checked_add(hdr.k_size)
                    .and_then(|v| v.checked_add(hdr.l_size))
                    .and_then(|v| v.checked_add(hdr.c_size))
                    .ok_or(LsaError::OffsetOverflow)?;

                let found_payload_data_end =
                    found_payload_data_start.checked_add(hdr.payload_data_size).ok_or(LsaError::OffsetOverflow)?;

                if hdr.payload_data_size == data.len()
                    && data == &self.flash_storage.log()[found_payload_data_start..found_payload_data_end]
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
                .and_then(|v| v.checked_add(hdr.c_size))
                .and_then(|v| v.checked_add(hdr.payload_data_size))
                .ok_or(LsaError::OffsetOverflow)?;
            if cursor > self.flash_storage.capacity() {
                return Err(LsaError::ReadPastEndOfLog);
            }
            // Parse the next record.
            // Propagate errors rather than silently ignoring them.
            hdr = RecordHeader::from_log_cursor(self.flash_storage.log(), cursor)?;

            log::info!("read_cursor {cursor}");
        }

        // Cursor now points to unwritten flash at the end of the log.
        log::info!("append_offset {cursor}");

        let record_size =
            RecordHeader::key_size_unchecked(key) + VariableU14::encoded_size_unchecked(data.len()) + data.len();
        if cursor + record_size > self.flash_storage.capacity() {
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

    /// Write data to flash splitting it into `PAGE_SIZE` chunks using `write_page_to_flash`.
    /// It accounts for the case where `data.len() > PAGE_SIZE`.
    /// Note that offset can be any value, it does not have to be a multiple of `PAGE_SIZE`.
    /// # Errors
    fn flash_write(&mut self, offset: usize, data: &[u8]) -> Result<(), LsaError> {
        let mut page_buffer = [0u8; PAGE_SIZE];

        let mut pos = offset;
        let mut remaining = data;

        while !remaining.is_empty() {
            let page_index = pos / PAGE_SIZE;
            let flash_offset = page_index * PAGE_SIZE;

            // Get the existing contents of the page.
            page_buffer.copy_from_slice(&self.flash_storage.log()[flash_offset..flash_offset + PAGE_SIZE]);

            let page_offset = pos - flash_offset;
            let bytes_to_end_of_page = PAGE_SIZE - page_offset;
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

    const PAGE_SIZE: usize = STD_PAGE_SIZE;
    const SECTOR_SIZE: usize = 0x1000;
    const TEST_FLASH_SIZE: usize = SECTOR_SIZE * 4;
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
        let mut flash = [0xFFu8; TEST_FLASH_SIZE];
        let flash_storage = StdFlash::new(&mut flash);
        let mut lsa_writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

        let data = [0x11, 0x22, 0x33, 0x44];
        _ = lsa_writer.flash_write(100, &data);

        assert_eq!(data[0], flash[100]);
        assert_eq!(data[1], flash[101]);
        assert_eq!(data[2], flash[102]);
        assert_eq!(data[3], flash[103]);

        let mut result = [0u8; 4];
        result.copy_from_slice(&flash[100..104]);
        assert_eq!(data, result);
    }
    #[test]
    fn write_exactly_one_page() {
        let mut flash = [0xFFu8; TEST_FLASH_SIZE];
        let flash_storage = StdFlash::new(&mut flash);
        let mut lsa_writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

        let data = [0x42; PAGE_SIZE];

        _ = lsa_writer.flash_write(0, &data);

        let mut result = [0u8; PAGE_SIZE];
        result.copy_from_slice(&flash[..PAGE_SIZE]);
        assert_eq!(data, result);
    }
    #[test]
    fn write_across_page_boundary() {
        const LEN: usize = 16;
        let offset = 240;

        let mut flash = [0xFFu8; TEST_FLASH_SIZE];
        let flash_storage = StdFlash::new(&mut flash);
        let mut lsa_writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

        // Starts 16 bytes before the end of page 0.
        let data = [0x42; LEN];

        _ = lsa_writer.flash_write(offset, &data);

        let mut result = [0u8; LEN];
        result.copy_from_slice(&flash[offset..offset + LEN]);
        assert_eq!(data, result);
    }
    #[test]
    fn write_spanning_multiple_pages() {
        let mut flash = [0xFFu8; TEST_FLASH_SIZE];
        let flash_storage = StdFlash::new(&mut flash);
        let mut lsa_writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

        let data = vec![0x42; 600];

        _ = lsa_writer.flash_write(100, &data);

        let mut result = [0u8; 600];
        result.copy_from_slice(&flash[100..700]);
        assert_eq!(data, result);
    }

    #[test]
    fn preserves_bytes_outside_write() {
        let mut flash = [0xFFu8; TEST_FLASH_SIZE];

        // Put some existing data in the mock flash.
        flash[90] = 0xAA;
        flash[100] = 0xBB;
        flash[110] = 0xCC;
        flash[200] = 0xDD;

        let flash_storage = StdFlash::new(&mut flash);
        let mut lsa_writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

        let data = [0x11, 0x22, 0x33];

        _ = lsa_writer.flash_write(100, &data);

        assert_eq!(flash[90], 0xAA);
        assert_eq!(flash[100], 0x11);
        assert_eq!(flash[101], 0x22);
        assert_eq!(flash[102], 0x33);
        assert_eq!(flash[110], 0xCC);
        assert_eq!(flash[200], 0xDD);
    }

    #[test]
    fn write_at_start_of_flash() {
        let mut flash = [0xFFu8; TEST_FLASH_SIZE];
        let flash_storage = StdFlash::new(&mut flash);
        let mut lsa_writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

        let data = [1, 2, 3, 4];

        _ = lsa_writer.flash_write(0, &data);

        let mut result = [0u8; 4];
        result.copy_from_slice(&flash[..4]);
        assert_eq!(data, result);
    }

    #[test]
    fn write_at_end_of_flash() {
        let mut flash = [0xFFu8; TEST_FLASH_SIZE];
        let flash_storage = StdFlash::new(&mut flash);
        let mut lsa_writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

        let offset = TEST_FLASH_SIZE - 10;
        let data = [0x55; 10];

        _ = lsa_writer.flash_write(offset, &data);

        let mut result = [0u8; 10];
        result.copy_from_slice(&flash[offset..TEST_FLASH_SIZE]);
        assert_eq!(data, result);
    }
    #[test]
    fn unaligned_write_preserves_entire_page() {
        let mut flash = [0xFFu8; TEST_FLASH_SIZE];

        #[allow(clippy::cast_possible_truncation)]
        for (i, item) in flash.iter_mut().enumerate().take(STD_PAGE_SIZE) {
            *item = i as u8;
        }

        let flash_storage = StdFlash::new(&mut flash);
        let mut lsa_writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

        let data = [
            0x24, // 0x64 -> 0x24
            0x01, // 0x65 -> 0x01
            0x02, // 0x66 -> 0x02
        ];

        _ = lsa_writer.flash_write(100, &data);

        let mut result = [0u8; STD_PAGE_SIZE];
        result.copy_from_slice(&flash[..STD_PAGE_SIZE]);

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
        let mut flash = [0xFFu8; TEST_FLASH_SIZE];

        flash[100] = 0x00;

        let flash_storage = StdFlash::new(&mut flash);
        let mut lsa_writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

        let result = lsa_writer.flash_write(100, &[0xFF]);

        assert!(result.is_err());

        // The flash must remain unchanged.
        assert_eq!(0, flash[100]);
    }

    // =========================================================================
    // 1. HAPPY PATH TESTS
    // =========================================================================

    #[test]
    fn test_clear_live_bit() {
        let mut flash = [0xFFu8; TEST_FLASH_SIZE];
        let flash_storage = StdFlash::new(&mut flash);
        let mut lsa_writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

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

        assert_eq!(0x7F, flash[0]);
        assert_eq!(0x7F, flash[254]);
        assert_eq!(0x7F, flash[255]);
        assert_eq!(0x7F, flash[256]);
        assert_eq!(0x7F, flash[1023]);
        assert_eq!(0x7F, flash[1024]);
        assert_eq!(0x7F, flash[1025]);
        assert_eq!(0x7F, flash[1026]);
    }
    #[test]
    fn append_should_pack_small_record_into_fresh_flash_correctly() {
        let data = b"hello";

        let mut flash = [0xFFu8; TEST_FLASH_SIZE];
        let flash_storage = StdFlash::new(&mut flash);
        let mut lsa_writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

        let key = 0x0001;
        assert!(Key::is_valid(key));
        let result = RecordHeader::from_log_cursor(lsa_writer.flash_storage.log(), 0);
        assert!(result.is_ok());
        if let Ok(hdr) = result {
            assert_eq!(hdr.key, Key::ERASED_FLASH_WORD);
            assert_eq!(hdr.payload_data_size, 0);
            assert_eq!(hdr.k_size, 2);
            assert_eq!(hdr.l_size, 1);
        }
        let result = lsa_writer.write_record_no_crc(key, data);

        assert_eq!(result, Ok(None));
        assert_eq!([0x81, 0x05, b'h', b'e', b'l', b'l', b'o'], flash[0..7]);
        assert_eq!(u16::from_be_bytes([flash[0], flash[1]]), 0x8105);
        assert_eq!(flash[1], 5);
        assert_eq!(&flash[2..7], data);
    }

    #[test]
    fn append_should_support_large_payloads_crossing_multiple_page_boundaries() {
        // Create a payload larger than a single PAGE_SIZE flash page
        let data = &[0xAAu8; 300];

        let mut flash = [0xFFu8; TEST_FLASH_SIZE];
        let flash_storage = StdFlash::new(&mut flash);
        let mut lsa_writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

        let result = lsa_writer.write_record_no_crc(0x0001, data);

        assert_eq!(result, Ok(None));
        assert_eq!(flash[0..3], [0x81, 0x40, 0xEC]);

        #[allow(clippy::cast_possible_truncation)]
        let result = VariableU14::encode(data.len() as u16);
        assert!(result.is_ok());
        if let Ok(([bytes_0, bytes_1, ..], _size)) = result {
            assert_eq!(bytes_0, flash[1]);
            assert_eq!(bytes_1, flash[2]);
            assert_eq!(&flash[3..303], &data[..]);
        }
    }

    // =========================================================================
    // 2. EDGE CASE TESTS
    // =========================================================================

    #[test]
    fn append_should_invalidate_old_duplicate_key_by_clearing_top_bit() {
        let mut flash = [0xFFu8; TEST_FLASH_SIZE];
        let flash_storage = StdFlash::new(&mut flash);
        let mut lsa_writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

        let key = 0x000A;
        assert!(Key::is_valid(key));
        let result = lsa_writer.write_record_no_crc(key, b"version_1");
        assert_eq!(lsa_writer.flash_storage.log()[0..7], [0x8A, 0x09, b'v', b'e', b'r', b's', b'i']);
        assert_eq!(result, Ok(None));

        let _result = lsa_writer.write_record_no_crc(key, b"2_version_updated");
        // Check the first record: The top bit must be flipped from 1 to 0 (0x8A -> 0x0A)
        assert_eq!(flash[0..7], [0x0A, 9, b'v', b'e', b'r', b's', b'i']);
        assert_eq!(flash[11..19], [0x8A, 17, b'2', b'_', b'v', b'e', b'r', b's']);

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
        let mut flash = [0xFFu8; TEST_FLASH_SIZE];
        let flash_storage = StdFlash::new(&mut flash);
        let mut lsa_writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

        let result = lsa_writer.write_record_no_crc(0x8001, b"error_test");

        assert_eq!(result, Err(LsaError::InvalidKey));
    }

    #[test]
    fn append_should_fail_with_bank_full_error_when_space_runs_out() {
        // Create a payload that will exceed the size of the 4096-byte sector
        let payload = [0x55u8; 8193];

        let mut flash = [0xFFu8; 4096];
        let flash_storage = StdFlash::new(&mut flash);
        let mut lsa_writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

        let result = lsa_writer.write_record_no_crc(0x0002, &payload);

        assert_eq!(result, Err(LsaError::FlashBankFull));
    }
    #[test]
    fn append_should_invalidate_old_duplicate_key_by_clearing_top_bit2() {
        init_logging();

        log::info!("Starting test");

        let mut flash = [0xFFu8; TEST_FLASH_SIZE];
        let flash_storage = StdFlash::new(&mut flash);
        let mut lsa_writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

        let key: u16 = 0x000A;

        // 1. Append the first version of the record
        let payload_1 = b"vwxyz";

        let result_1 = lsa_writer.write_record_no_crc(key, payload_1);

        assert_eq!(result_1, Ok(None));
        assert_eq!(lsa_writer.flash_storage.log()[0..7], [0x8A, 0x05, b'v', b'w', b'x', b'y', b'z']);
        assert_eq!(lsa_writer.flash_storage.log()[7..16], [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);

        // Act: Append a second version of the exact same key
        let payload_2 = b"ABCDEF";
        let result_2 = lsa_writer.write_record_no_crc(key, payload_2);

        assert_eq!(result_2, Ok(Some(())));

        // Pull the final physical state of the flash chip to verify the bitwise changes
        assert_eq!(lsa_writer.flash_storage.log()[0..7], [0x0A, 0x05, b'v', b'w', b'x', b'y', b'z']);

        assert_eq!(lsa_writer.flash_storage.log()[7..16], [0x8A, 0x06, b'A', b'B', b'C', b'D', b'E', b'F', 0xFF]);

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

        let mut flash = [0xFFu8; TEST_FLASH_SIZE];
        let flash_storage = StdFlash::new(&mut flash);
        let mut lsa_writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

        assert_eq!([0xff, 0xff], lsa_writer.flash_storage.log()[0..2]);

        // 1. Append the first version of the data
        let payload1 = b"AB";
        let res1 = lsa_writer.write_record_no_crc(key, payload1);
        assert_eq!(Ok(None), res1);
        assert_eq!(lsa_writer.flash_storage.log()[0..5], [0xD1, 0xF4, 0x02, b'A', b'B']);

        // 2. Append the second version of the same key (triggers the in-place bit flip on v1)
        let payload2 = b"XY";
        let res2 = lsa_writer.write_record_no_crc(key, payload2);
        assert_eq!(Ok(Some(())), res2);
        assert_eq!(lsa_writer.flash_storage.log()[0..5], [0x51, 0xF4, 0x02, b'A', b'B']);
        assert_eq!(lsa_writer.flash_storage.log()[5..10], [0xD1, 0xF4, 0x02, b'X', b'Y']);
        assert_eq!(lsa_writer.flash_storage.log()[10..15], [0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);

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
        let mut flash = [0xFFu8; TEST_FLASH_SIZE];

        // Simulate a corrupted record header.
        flash[0] = 0x00;
        flash[1] = 0x00;

        let original_flash = flash;

        let flash_storage = StdFlash::new(&mut flash);
        let mut writer = LsaWriter::<StdFlash, PAGE_SIZE>::new(flash_storage);

        let result = writer.write_record_no_crc(0x0001, b"hello");

        // The malformed header must produce an error.
        assert!(result.is_err());

        // No flash contents should have been modified.
        assert_eq!(writer.flash_storage.log(), &original_flash);
    }
}
