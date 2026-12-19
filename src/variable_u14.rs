/// Represents a `u16` using a 14-bit `CVarint` (Bijective/Shifted Varint) encoding,
/// (a variable-length encoding optimized for 1 and 2-byte values).
///
/// It uses bit 6 first byte as a continuation flag, and applies an offset of 64 so no bit space is wasted
/// and so there are no redundant representation.
///
/// Bit 7 of the first byte is reserved, so the caller can safely use it as a flag.
///
/// 0 to 63 (0x3F): Stored in 1 byte (00xxxxxx).
/// 64 to 16,447 (0x403F): Stored in 2 bytes.The first byte is 01xxxxxx. The second byte is yyyyyyyy (all 8 bits are data).
///
/// The offset ensures that each value has exactly one canonical representation.
/// There are no redundant representations (like encoding zero as 0x00 or 0x40 0x00),
/// This means you get a full 14 bits of payload (ie 0x3FFF) across the two bytes, allowing you to store values up to 0x403F (16,447).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct VariableU14;

impl VariableU14 {
    /// Maximum value that can be stored in a `u8`.
    pub const MAX_1_BYTE_VALUE_U8: u8 = 0x3F;
    /// Maximum value that can be stored in a `u8`.
    pub const MAX_1_BYTE_VALUE_U16: u16 = 0x3F;
    /// Maximum value that can be stored in a `u16`.
    pub const MAX_2_BYTE_VALUE: u16 = 0x403F;
    /// Continuation flag indicating value is stored in 2 bytes.
    const CONTINUATION_FLAG_U16: u16 = 0x4000;
    /// Continuation flag indicating value is stored in 2 bytes.
    const CONTINUATION_FLAG_U8: u8 = 0x40;
    /// Unreserved mask for clearing the reserved bit.
    pub const UNRESERVED_MASK_U8: u8 = 0x3F;
    /// Unreserved mask for clearing the reserved bit.
    pub const UNRESERVED_MASK_U16: u16 = 0x3FFF;
    const OFFSET: u16 = Self::MAX_1_BYTE_VALUE_U16 + 1;
    /// Bit 7 of the first byte is reserved.
    pub const RESERVED_FLAG_U8: u8 = 0x80;
    /// Bit 7 of the first byte is reserved.
    pub const RESERVED_FLAG_U16: u16 = 0x8000;
}

impl VariableU14 {
    /// Returns the number of bytes required to encode `value`.
    #[inline]
    #[must_use]
    pub const fn encoded_size_u8(value: u8) -> usize {
        if value <= Self::MAX_1_BYTE_VALUE_U8 { 1 } else { 2 }
    }

    /// Returns the number of bytes required to encode `value`.
    /// # Errors
    /// Returns error if the `value` is greater than `MAX_2_BYTE_VALUE`.
    #[inline]
    #[allow(clippy::result_unit_err)]
    pub const fn encoded_size_u16(value: u16) -> Result<usize, ()> {
        if value <= Self::MAX_1_BYTE_VALUE_U16 {
            Ok(1)
        } else if value <= Self::MAX_2_BYTE_VALUE {
            Ok(2)
        } else {
            Err(())
        }
    }

    /// Returns the number of bytes required to encode `value`.
    /// Assumes `value <= Self::MAX_1_BYTE_VALUE_U16`.
    #[inline]
    #[allow(clippy::result_unit_err)]
    #[must_use]
    pub const fn encoded_size_unchecked(value: usize) -> usize {
        if value <= Self::MAX_1_BYTE_VALUE_U16 as usize { 1 } else { 2 }
    }

    /// Encodes a payload length into a fixed-size array on the stack.
    /// Returns a tuple containing the stack array and the number of valid bytes written (1 or 2).
    /// Supported range: 0 to 16,447 bytes.
    /// # Errors
    /// Returns `VariableU14Error::ValueTooLarge` if the value to be encoded is > 0x403F.
    #[inline]
    pub fn encode(value: u16) -> Result<([u8; 2], usize), VariableU14Error> {
        const MASK: u16 = !VariableU14::RESERVED_FLAG_U16;
        let flag_u16 = value & Self::RESERVED_FLAG_U16;
        let value = value & MASK;

        if value <= Self::MAX_1_BYTE_VALUE_U16 {
            let flag_u8 = (flag_u16 >> 8) as u8;
            Ok(([value.to_le_bytes()[0] | flag_u8, 0], 1))
        } else if value <= Self::MAX_2_BYTE_VALUE {
            let bytes =
                ((value - (Self::MAX_1_BYTE_VALUE_U16 + 1)) | Self::CONTINUATION_FLAG_U16 | flag_u16).to_be_bytes();
            Ok((bytes, 2))
        } else {
            Err(VariableU14Error::ValueTooLarge)
        }
    }

    /// Returns a tuple containing the decoded `u16` value and how many bytes were consumed (1 or 2).
    /// Preserves the value of the reserved bit.
    /// Supports trailing bytes, which is useful when parsing a stream.
    /// # Errors
    /// Returns `VariableU14Error::OutOfRange` if the decoded value is > 0x407F.
    pub fn decode(value: &[u8]) -> Result<(u16, usize), VariableU14Error> {
        let first = *value.first().ok_or(VariableU14Error::EmptySlice)?;
        if first & Self::CONTINUATION_FLAG_U8 == 0 {
            let decoded = u16::from(first & Self::UNRESERVED_MASK_U8);
            let flag = (first & Self::RESERVED_FLAG_U8) != 0;
            let decoded_with_flag = if flag { decoded | Self::RESERVED_FLAG_U16 } else { decoded };
            return Ok((decoded_with_flag, 1));
        }
        if value.len() < 2 {
            return Err(VariableU14Error::SliceTooSmall);
        }
        let decoded = u16::from_be_bytes([first & Self::UNRESERVED_MASK_U8, value[1]]) + Self::OFFSET;
        let flag = (first & Self::RESERVED_FLAG_U8) != 0;
        let decoded_with_flag = if flag { decoded | Self::RESERVED_FLAG_U16 } else { decoded };
        if decoded <= Self::MAX_2_BYTE_VALUE { Ok((decoded_with_flag, 2)) } else { Err(VariableU14Error::OutOfRange) }
    }

    /// Returns the decoded `u16` value.
    /// # Errors
    /// Returns `VariableU14Error::OutOfRange` if the decoded value is > 0x807F.
    #[inline]
    pub fn decode_2_bytes(bytes: [u8; 2]) -> Result<u16, VariableU14Error> {
        if bytes[0] & Self::CONTINUATION_FLAG_U8 == 0 {
            return Err(VariableU14Error::OutOfRange);
        }
        let decoded = u16::from_be_bytes([bytes[0] & Self::UNRESERVED_MASK_U8, bytes[1]]) + Self::OFFSET;
        let flag = (bytes[0] & Self::RESERVED_FLAG_U8) != 0;
        let decoded_with_flag = if flag { decoded | Self::RESERVED_FLAG_U16 } else { decoded };
        if decoded <= Self::MAX_2_BYTE_VALUE { Ok(decoded_with_flag) } else { Err(VariableU14Error::OutOfRange) }
    }
    /*/// Decodes a value and extracts the caller-reserved flag (bit 7).
    /// Returns `(decoded_value, reserved_flag, bytes_consumed)`.
    /// The reserved flag is extracted from the first byte and does not affect the decoded value.
    ///
    /// # Errors
    /// Returns the same errors as `decode()`.
    #[inline]
    pub fn decode_with_flag(value: &[u8]) -> Result<(u16, bool, usize), VariableU14Error> {
        let first = *value.first().ok_or(VariableU14Error::EmptySlice)?;
        let flag = (first & Self::RESERVED_FLAG_U8) != 0;
        let (decoded, consumed) = Self::decode(value)?;

        Ok((decoded, flag, consumed))
    }*/
}

/// Errors for encoding and decoding `VariableU16`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VariableU14Error {
    /// The buffer passed to the decoder was empty.
    EmptySlice,
    /// The first byte indicated a 2-byte value, but the buffer only had 1 byte.
    SliceTooSmall,
    /// The requested length exceeds the maximum 2-byte capacity (32,895).
    ValueTooLarge,
    /// The decoded value was out of range.
    OutOfRange,
}

#[cfg(test)]
mod test_traits {
    use super::*;

    fn is_full<T: Sized + Send + Sync + Unpin + Copy + Clone + Default + PartialEq>() {}
    fn is_enum_err<T: Sized + Send + Sync + Unpin + Eq + PartialEq>() {}

    #[test]
    fn normal_types() {
        is_full::<VariableU14>();
        is_enum_err::<VariableU14Error>();
    }
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn test_boundaries() {
        // Test 1-byte lower/upper bounds
        assert_eq!(VariableU14::encode(0), Ok(([0x00, 0x00], 1)));
        assert_eq!(VariableU14::encode(5), Ok(([0x05, 0x00], 1)));
        assert_eq!(VariableU14::encode(63), Ok(([0x3F, 0x00], 1)));

        // Test 2-byte lower/upper bounds
        assert_eq!(VariableU14::encode(64), Ok(([0x40, 0x00], 2)));
        assert_eq!(VariableU14::encode(128), Ok(([0x40, 0x40], 2)));
        assert_eq!(VariableU14::encode(255), Ok(([0x40, 0xBF], 2)));
        assert_eq!(VariableU14::encode(0x0721), Ok(([0x46, 0xE1], 2)));
        assert_eq!(VariableU14::encode(0x01234), Ok(([0x51, 0xF4], 2)));
        assert_eq!(VariableU14::encode(VariableU14::MAX_2_BYTE_VALUE - 1), Ok(([0x7F, 0xFE], 2)));
        assert_eq!(VariableU14::encode(VariableU14::MAX_2_BYTE_VALUE), Ok(([0x7F, 0xFF], 2)));

        // Test decoding back to original values
        assert_eq!(VariableU14::decode(&[0x00]), Ok((0, 1)));
        assert_eq!(VariableU14::decode(&[0x05]), Ok((5, 1)));
        assert_eq!(VariableU14::decode(&[0x3F]), Ok((63, 1)));
        assert_eq!(VariableU14::decode(&[0x3F | VariableU14::RESERVED_FLAG_U8]), Ok((63 | 0x8000, 1)));
        assert_eq!(VariableU14::decode(&[0x40, 0x00]), Ok((64, 2)));
        assert_eq!(VariableU14::decode(&[0x46, 0xE1]), Ok((0x0721, 2)));
        assert_eq!(VariableU14::decode(&[0x6F, 0xFF]), Ok((0x303F, 2)));
        assert_eq!(VariableU14::decode(&[0x6F, 0xFF]), Ok((0x303F, 2)));
        assert_eq!(VariableU14::decode(&[0x7F, 0xFE]), Ok((VariableU14::MAX_2_BYTE_VALUE - 1, 2)));
        assert_eq!(VariableU14::decode(&[0x7F, 0xFF]), Ok((VariableU14::MAX_2_BYTE_VALUE, 2)));
        assert_eq!(VariableU14::decode(&[0xFF, 0xFE]), Ok(((VariableU14::MAX_2_BYTE_VALUE - 1) | 0x8000, 2)));
        assert_eq!(VariableU14::decode(&[0xFF, 0xFF]), Ok((VariableU14::MAX_2_BYTE_VALUE | 0x8000, 2)));

        assert_eq!(VariableU14::decode_2_bytes([0x40, 0x00]), Ok(64));
        assert_eq!(VariableU14::decode_2_bytes([0x40, 0x01]), Ok(65));
        assert_eq!(VariableU14::decode_2_bytes([0x30, 0x00]), Err(VariableU14Error::OutOfRange));
        assert_eq!(VariableU14::decode_2_bytes([0x46, 0xE1]), Ok(0x0721));
        assert_eq!(VariableU14::decode_2_bytes([0x7F, 0xFE]), Ok(VariableU14::MAX_2_BYTE_VALUE - 1));
        assert_eq!(VariableU14::decode_2_bytes([0x7F, 0xFF]), Ok(VariableU14::MAX_2_BYTE_VALUE));
        assert_eq!(VariableU14::decode_2_bytes([0xFF, 0xFE]), Ok((VariableU14::MAX_2_BYTE_VALUE - 1) | 0x8000));
        assert_eq!(VariableU14::decode_2_bytes([0xFF, 0xFF]), Ok(VariableU14::MAX_2_BYTE_VALUE | 0x8000));
    }
    #[test]
    fn test_exhaustive_fuzz_and_boundaries() {
        // Exhaustively test every single valid length value from 0 to 16,447
        for original_length in 0..=VariableU14::MAX_2_BYTE_VALUE {
            // Encode the value
            let result = VariableU14::encode(original_length);
            assert!(result.is_ok());
            if let Ok((encoded_bytes, bytes_written)) = result {
                // Validate expected byte count boundaries
                if original_length <= 63 {
                    assert_eq!(bytes_written, 1, "Value {original_length} should take exactly 1 byte");
                    assert_eq!((encoded_bytes[0] & 0x40), 0, "1-byte values must have MSB set to 0");
                } else {
                    assert_eq!(bytes_written, 2, "Value {original_length} should take exactly 2 bytes");
                    assert_eq!((encoded_bytes[0] & 0x40), 0x40, "2-byte values must have MSB set to 1");
                }

                // Slice the array to what was written to simulate file streaming
                let serialized_slice = &encoded_bytes[0..bytes_written];

                // Decode the value back
                let result = VariableU14::decode(serialized_slice);
                assert!(result.is_ok());
                if let Ok((decoded_length, bytes_read)) = result {
                    // Assert matching integrity
                    assert_eq!(original_length, decoded_length, "Mismatch at value {original_length}");
                    assert_eq!(bytes_written, bytes_read, "Byte consumption mismatch at value {original_length}");
                }
            }
        }
    }

    #[test]
    fn test_error_handling_and_overflows() {
        // Test value too large for the 2-byte limit
        assert_eq!(VariableU14::encode(16_448), Err(VariableU14Error::ValueTooLarge));
        assert_eq!(VariableU14::encode(u16::MAX), Err(VariableU14Error::ValueTooLarge));

        // Test completely empty buffer passed to decoder
        let empty_buffer: [u8; 0] = [];
        assert_eq!(VariableU14::decode(&empty_buffer), Err(VariableU14Error::EmptySlice));

        // Test buffer too small (First byte screams "2 bytes coming", but slice cuts off)
        let incomplete_buffer = [0x40]; // Indicates a 2-byte sequence
        assert_eq!(VariableU14::decode(&incomplete_buffer), Err(VariableU14Error::SliceTooSmall));
    }

    #[test]
    fn test_bijective_uniqueness() {
        // This test ensures Option 2 duplicates are mathematically impossible.
        // If an attacker forces a 2-byte structure containing a 0 payload value ([0x40, 0x00]),
        // it must decode uniquely to 64, NOT 0.
        let malicious_zero_payload = [0x40, 0x00];
        let result = VariableU14::decode(&malicious_zero_payload);
        assert!(result.is_ok());
        if let Ok((decoded, bytes_read)) = result {
            assert_eq!(decoded, 64, "Malicious payload must uniquely map to 128 to prevent exploit duplicates");
            assert_eq!(bytes_read, 2);
        }
    }
    #[test]
    fn test_reserved_flag() {
        // One-byte value with reserved flag set.
        assert_eq!(VariableU14::decode(&[0x80 | 0x3F]), Ok((0x8000 | 0x3F, 1)));

        // Two-byte value with reserved flag set.
        assert_eq!(VariableU14::decode(&[0x80 | 0x40, 0x00]), Ok((0x8000 | 0x40, 2)));

        // Maximum value with reserved flag set.
        assert_eq!(VariableU14::decode(&[0x80 | 0x7F, 0xFF]), Ok((0x8000 | VariableU14::MAX_2_BYTE_VALUE, 2)));
    }
    /*#[test]
    fn test_decode_with_flag() {
        // One-byte value, flag clear.
        assert_eq!(VariableU14::decode_with_flag(&[0x3F]), Ok((63, false, 1)));

        // One-byte value, flag set.
        assert_eq!(VariableU14::decode_with_flag(&[0xBF]), Ok((63, true, 1)));

        // Two-byte value, flag clear.
        assert_eq!(VariableU14::decode_with_flag(&[0x40, 0x40]), Ok((128, false, 2)));

        // Two-byte value, flag set.
        assert_eq!(VariableU14::decode_with_flag(&[0xC0, 0x40]), Ok((128, true, 2)));
    }*/
}
