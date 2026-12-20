use super::{LsaError, VariableU14};

/// Record key.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Key;

#[allow(missing_docs)]
impl Key {
    pub const ERASED_FLASH_WORD: u16 = 0xFFFF;
    pub const ERASED_FLASH_BYTE: u8 = 0xFF;

    /// Minimum allowed key value (key of 0 is not allowed).
    pub const KEY_MIN: u16 = 0x0001;
    /// Maximum allowed key value, reserve `MAX_2_BYTE_VALUE` for Sentinel Record.
    pub const KEY_MAX: u16 = VariableU14::MAX_2_BYTE_VALUE - 1;

    /// Top bit set means record is live, top bit clear means record is deleted.
    pub const LIVE_BIT_MASK: u16 = 0x8000;
    /// Mask to obtain part of key used for identification.
    pub const ID_MASK: u16 = 0x7FFF;

    /// SENTINEL record is reserved for use by garbage collection, it is never deleted.
    pub const SENTINEL: u16 = 0xFFFE;

    /// Returns `true` if key is in valid range.
    #[inline]
    #[must_use]
    pub fn is_valid(key: u16) -> bool {
        (Self::KEY_MIN..=Self::KEY_MAX).contains(&key)
    }

    /// Returns `true` if the key is marked as deleted.
    #[inline]
    #[must_use]
    pub fn is_deleted(key: u16) -> bool {
        key & Self::LIVE_BIT_MASK == 0
    }

    /// Returns `true` if the key is live (not marked as deleted).
    #[inline]
    #[must_use]
    pub fn is_live(key: u16) -> bool {
        key & Self::LIVE_BIT_MASK != 0
    }
}

/// Record header.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RecordHeader {
    /// Record key.
    pub key: u16,
    /// Size of record payload data, excluding the CRC byte if there was one.
    pub payload_data_size: usize,
    /// Size of key field.
    pub k_size: usize,
    /// Size of length field.
    pub l_size: usize,
    /// Size of crc field (0 if no crc).
    pub c_size: usize,
}

impl RecordHeader {
    /// Returns `true` if the key is marked as deleted.
    #[inline]
    #[must_use]
    pub fn is_deleted(&self) -> bool {
        Key::is_deleted(self.key)
    }

    /// Returns `true` if the key is live (not marked as deleted).
    #[inline]
    #[must_use]
    pub fn key_is_live(&self) -> bool {
        Key::is_live(self.key)
    }

    /// Returns the number of bytes required to store the record key.
    #[inline]
    #[must_use]
    pub const fn k_size(k1: u8) -> usize {
        VariableU14::encoded_size_u8(k1)
    }

    /// The number of bytes required to store the key.
    #[inline]
    #[must_use]
    pub fn key_size_unchecked(key: u16) -> usize {
        const MASK: u16 = !VariableU14::RESERVED_FLAG_U16;
        VariableU14::encoded_size_unchecked((key & MASK) as usize)
    }

    /// # Errors
    #[inline]
    pub fn key_decode(log: &[u8], cursor: usize) -> Result<(u16, usize), LsaError> {
        let end = cursor.checked_add(2).ok_or(LsaError::OffsetOverflow)?;
        let key_bytes = log.get(cursor..end).ok_or(LsaError::ReadPastEndOfLog)?;
        VariableU14::decode(key_bytes).map_err(|_| LsaError::InvalidRecordKey)
    }

    /// # Errors
    /// Returns the number of bytes required to store the record length.
    #[inline]
    #[must_use]
    pub const fn l_size(l1: u8) -> usize {
        VariableU14::encoded_size_u8(l1 & VariableU14::UNRESERVED_MASK_U8)
    }

    /// Returns the number of bytes required to store the crc length (0 if no crc, otherwise 1).
    #[inline]
    #[must_use]
    pub const fn c_size(l1: u16) -> usize {
        if l1 & VariableU14::RESERVED_FLAG_U16 == 0 { 0 } else { 1 }
    }

    /// Returns the record header at the cursor position.
    ///
    /// # Errors
    /// Returns error if the log is shorter than the header.
    #[inline]
    pub fn from_log_cursor(log: &[u8], cursor: usize) -> Result<Self, LsaError> {
        // We need at least 2 bytes, one for the key and one for the length
        let check_end = cursor.checked_add(2).ok_or(LsaError::OffsetOverflow)?;
        if check_end > log.len() {
            return Err(LsaError::ReadPastEndOfLog);
        }

        // Stop early if we hit erased flash at the end of the log
        if log[cursor] == Key::ERASED_FLASH_BYTE && log[cursor + 1] == Key::ERASED_FLASH_BYTE {
            return Ok(Self { key: Key::ERASED_FLASH_WORD, payload_data_size: 0, k_size: 2, l_size: 1, c_size: 0 });
        }

        let (key, k_size) = RecordHeader::key_decode(log, cursor).map_err(|_| LsaError::InvalidRecordKey)?;
        if !Key::is_valid(key & Key::ID_MASK) {
            return Err(LsaError::InvalidKey);
        }
        let l_offset = cursor.checked_add(k_size).ok_or(LsaError::OffsetOverflow)?;
        if l_offset >= log.len() {
            return Err(LsaError::ReadPastEndOfLog);
        }
        // Determine size of length field.
        let l_size = Self::l_size(log[l_offset]);

        let payload_offset = l_offset.checked_add(l_size).ok_or(LsaError::OffsetOverflow)?;
        if payload_offset > log.len() {
            return Err(LsaError::ReadPastEndOfLog);
        }

        // Decode payload size. This includes the CRC byte, if there is one.
        let (payload_size, payload_l_size) =
            VariableU14::decode(&log[l_offset..payload_offset]).map_err(|_| LsaError::ReadPayloadLengthOutOfRange)?;
        if payload_l_size != l_size {
            return Err(LsaError::CorruptedHeader);
        }
        let c_size = Self::c_size(payload_size);
        // Clear the reserved bit.
        let payload_size = payload_size & VariableU14::UNRESERVED_MASK_U16;

        // Return the length of the payload_data, which excludes the CRC byte, if there was one.
        let payload_data_size = usize::from(payload_size) - c_size;

        Ok(Self { key, payload_data_size, k_size, l_size, c_size })
    }
}

#[cfg(test)]
mod test_traits {
    use super::*;

    fn is_full<T: Sized + Send + Sync + Unpin + Copy + Clone + Default + PartialEq>() {}

    #[test]
    fn normal_types() {
        is_full::<Key>();
        is_full::<RecordHeader>();
    }
}
