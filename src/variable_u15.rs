/// Represents a `u16` using a 15-bit `CVarint` (Bijective/Shifted Varint) encoding,
/// (a variable-length encoding optimized for 1 and 2-byte values).
///
/// It uses the MSB of the first byte as a continuation flag, and applies an offset of 128 so no bit space is wasted
/// and so there are no redundant representation.
///
/// 0 to 127 (0x7F): Stored in 1 byte (0xxxxxxx).
/// 128 to 32,895 (0x807F): Stored in 2 bytes.The first byte is 1xxxxxxx. The second byte is yyyyyyyy (all 8 bits are data).
///
/// The offset ensures that each value has exactly one canonical representation.
/// There are no redundant representations (like encoding zero as 0x00 or 0x80 0x00),
/// This means you get a full 15 bits of payload (ie 0x7FFF) across the two bytes, allowing you to store values up to 0x807F (32,895).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct VariableU15;

impl VariableU15 {
    /// Maximum value that can be stored in a `u8`.
    pub const MAX_1_BYTE_VALUE: u16 = 0x7F;
    /// Maximum value that can be stored in a `u16`.
    pub const MAX_2_BYTE_VALUE: u16 = 0x807F;
    /// Continuation flag indicating value is stored in 2 bytes.
    pub const CONTINUATION_FLAG_U16: u16 = 0x8000;
    /// Continuation flag indicating value is stored in 2 bytes.
    pub const CONTINUATION_FLAG_U8: u8 = 0x80;
    /// Unreserved mask for clearing the reserved bit.
    pub const UNRESERVED_MASK_U8: u8 = 0x3F;
    /// Unreserved mask for clearing the reserved bit.
    pub const UNRESERVED_MASK_U16: u16 = 0x3FFF;
    const OFFSET: u16 = Self::MAX_1_BYTE_VALUE + 1;
}

impl VariableU15 {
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
        } else if value <= Self::MAX_2_BYTE_VALUE { Ok(2) } else { Err(()) }
    }

    /// Returns the number of bytes required to encode `value`.
    /// Assumes `value <= Self::MAX_1_BYTE_VALUE_U16`.
    #[inline]
    #[allow(clippy::result_unit_err)]
    pub const fn encoded_size_u16_unchecked(value: u16) -> usize {
        if value <= Self::MAX_1_BYTE_VALUE_U16 {
            1
        } else {
            2
        }
    }

    /// Encodes a payload length into a fixed-size array on the stack.
    /// Returns a tuple containing the stack array and the number of valid bytes written (1 or 2).
    /// Supported range: 0 to 32,895 bytes.
    /// # Errors
    /// Returns `VariableU15Error::ValueTooLarge` if the value to be encoded is > 0x807F.
    #[inline]
    pub fn encode(value: u16) -> Result<([u8; 2], usize), VariableU15Error> {
        if value <= Self::MAX_1_BYTE_VALUE {
            Ok(([value.to_le_bytes()[0], 0], 1))
        } else if value <= Self::MAX_2_BYTE_VALUE {
            let bytes = ((value - (Self::MAX_1_BYTE_VALUE + 1)) | Self::CONTINUATION_FLAG_U16).to_be_bytes();
            Ok((bytes, 2))
        } else {
            Err(VariableU15Error::ValueTooLarge)
        }
    }

    /// Returns a tuple containing the decoded `u16` value and how many bytes were consumed (1 or 2).
    /// Supports trailing bytes, which is useful when parsing a stream.
    /// # Errors
    /// Returns `VariableU15Error::OutOfRange` if the decoded value is > 0x807F.
    pub fn decode(value: &[u8]) -> Result<(u16, usize), VariableU15Error> {
        let first = *value.first().ok_or(VariableU15Error::EmptySlice)?;
        // Check if the continuation flag (highest bit) is set
        if (first & Self::CONTINUATION_FLAG_U8) == 0 {
            // continuation flag is clear: 1-byte length
            Ok((u16::from(value[0]), 1))
        } else {
            // continuation flag is set: 2-byte length
            if value.len() < 2 {
                return Err(VariableU15Error::SliceTooSmall);
            }
            // Construct a 2-byte array from our input value stripping out the continuation flag.
            let ret = u16::from_be_bytes([first & Self::UNRESERVED_MASK_U8, value[1]]) + Self::OFFSET;
            if ret <= Self::MAX_2_BYTE_VALUE { Ok((ret, 2)) } else { Err(VariableU15Error::OutOfRange) }
        }
    }

    /// Returns the decoded `u16` value.
    /// # Errors
    /// Returns `VariableU15Error::OutOfRange` if the decoded value is > 0x807F.
    #[inline]
    pub fn decode_2_bytes(bytes: [u8; 2]) -> Result<u16, VariableU15Error> {
        if bytes[0] & Self::CONTINUATION_FLAG_U8 == 0 {
            return Err(VariableU15Error::OutOfRange);
        }
        let decoded = u16::from_be_bytes([bytes[0] & Self::UNRESERVED_MASK_U8, bytes[1]]) + Self::OFFSET;
        if decoded <= Self::MAX_2_BYTE_VALUE { Ok(decoded) } else { Err(VariableU15Error::OutOfRange) }
    }
}

/// Errors for encoding and decoding `VariableU16`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VariableU15Error {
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
        is_full::<VariableU15>();
        is_enum_err::<VariableU15Error>();
    }
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn test_boundaries() {
        // Test 1-byte lower/upper bounds
        assert_eq!(VariableU15::encode(0), Ok(([0x00, 0x00], 1)));
        assert_eq!(VariableU15::encode(127), Ok(([0x7F, 0x00], 1)));

        // Test 2-byte lower/upper bounds
        assert_eq!(VariableU15::encode(128), Ok(([0x80, 0x00], 2)));
        assert_eq!(VariableU15::encode(255), Ok(([0x80, 0x7F], 2)));
        assert_eq!(VariableU15::encode(VariableU15::MAX_2_BYTE_VALUE), Ok(([0xFF, 0xFF], 2)));

        // Test decoding back to original values
        assert_eq!(VariableU15::decode(&[0x00]), Ok((0, 1)));
        assert_eq!(VariableU15::decode(&[0x7F]), Ok((127, 1)));
        assert_eq!(VariableU15::decode(&[0x80, 0x00]), Ok((128, 2)));
        assert_eq!(VariableU15::decode(&[0x80, 0x01]), Ok((129, 2)));
        assert_eq!(VariableU15::decode(&[0xBF, 0xFF]), Ok((0x407F, 2)));
        assert_eq!(VariableU15::decode(&[0xC0, 0x00]), Ok((0x4080, 2)));
        assert_eq!(VariableU15::decode(&[0xEF, 0xFF]), Ok((0x707F, 2)));
        assert_eq!(VariableU15::decode(&[0xFF, 0xFF]), Ok((VariableU15::MAX_2_BYTE_VALUE, 2)));

        assert_eq!(VariableU15::decode_2_bytes([0x80, 0x00]), Ok(128));
        assert_eq!(VariableU15::decode_2_bytes([0x80, 0x01]), Ok(129));
        assert_eq!(VariableU15::decode_2_bytes([0xC0, 0x00]), Ok(0x4080));
        assert_eq!(VariableU15::decode_2_bytes([0xFF, 0xFF]), Ok(VariableU15::MAX_2_BYTE_VALUE));
    }
    #[test]
    fn test_exhaustive_fuzz_and_boundaries() {
        // 1. Exhaustively test every single valid length value from 0 to 16,511
        for original_length in 0..=VariableU15::MAX_2_BYTE_VALUE {
            // Encode the value
            let result = VariableU15::encode(original_length);
            assert!(result.is_ok());
            if let Ok((encoded_bytes, bytes_written)) = result {
                // Validate expected byte count boundaries
                if original_length <= 127 {
                    assert_eq!(bytes_written, 1, "Value {original_length} should take exactly 1 byte");
                    assert_eq!((encoded_bytes[0] & 0x80), 0, "1-byte values must have MSB set to 0");
                } else {
                    assert_eq!(bytes_written, 2, "Value {original_length} should take exactly 2 bytes");
                    assert_eq!((encoded_bytes[0] & 0x80), 0x80, "2-byte values must have MSB set to 1");
                }

                // Slice the array to exactly what was written to simulate file streaming
                let serialized_slice = &encoded_bytes[0..bytes_written];

                // Decode the value back
                let result = VariableU15::decode(serialized_slice);
                assert!(result.is_ok());
                if let Ok((decoded_length, bytes_read)) = result {
                    // Assert exact matching integrity
                    assert_eq!(original_length, decoded_length, "Mismatch at value {original_length}");
                    assert_eq!(bytes_written, bytes_read, "Byte consumption mismatch at value {original_length}");
                }
            }
        }
    }

    #[test]
    fn test_error_handling_and_overflows() {
        // Test 1: Value too large for the 2-byte limit
        assert_eq!(VariableU15::encode(32_896), Err(VariableU15Error::ValueTooLarge));
        assert_eq!(VariableU15::encode(u16::MAX), Err(VariableU15Error::ValueTooLarge));

        // Test 2: Completely empty buffer passed to decoder
        let empty_buffer: [u8; 0] = [];
        assert_eq!(VariableU15::decode(&empty_buffer), Err(VariableU15Error::EmptySlice));

        // Test 3: Buffer too small (First byte screams "2 bytes coming", but slice cuts off)
        let incomplete_buffer = [0x80]; // Indicates a 2-byte sequence
        assert_eq!(VariableU15::decode(&incomplete_buffer), Err(VariableU15Error::SliceTooSmall));
    }

    #[test]
    fn test_bijective_uniqueness() {
        // This test ensures Option 2 duplicates are mathematically impossible.
        // If an attacker forces a 2-byte structure containing a 0 payload value ([0x80, 0x00]),
        // it must decode uniquely to 128, NOT 0.
        let malicious_zero_payload = [0x80, 0x00];
        let result = VariableU15::decode(&malicious_zero_payload);
        assert!(result.is_ok());
        if let Ok((decoded, bytes_read)) = result {
            assert_eq!(decoded, 128, "Malicious payload must uniquely map to 128 to prevent exploit duplicates");
            assert_eq!(bytes_read, 2);
        }
    }
    #[test]
    fn test_canonical_encoding() {
        for first in 0x80..=0xFF {
            for second in 0x00..=0xFF {
                let bytes = [first, second];
                let decoded = VariableU15::decode(&bytes);
                assert!(decoded.is_ok());
                if let Ok((value, consumed)) = decoded {
                    assert_eq!(consumed, 2);
                    let (encoded, written) = VariableU15::encode(value).unwrap();
                    assert_eq!(written, 2);
                    assert_eq!(encoded, bytes);
                }
            }
        }
    }
}
