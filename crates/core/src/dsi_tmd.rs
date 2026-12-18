//! `DSi_TMD.h`: the title metadata of `DSiWare`, needed to install it to NAND.

/// `TitleMetadataContent`: 36 bytes at the end of a [`TitleMetadata`].
pub const TITLE_METADATA_CONTENT_SIZE: usize = 36;
/// The size of a [`TitleMetadata`].
pub const TITLE_METADATA_SIZE: usize = 520;

/// Where the content entry starts.
const CONTENTS: usize = TITLE_METADATA_SIZE - TITLE_METADATA_CONTENT_SIZE;

/// Metadata for a `DSiWare` title, as its bytes.
///
/// See <https://problemkaputt.de/gbatek.htm#dsisdmmcdsiwareticketsandtitlemetadata>
#[derive(Clone, PartialEq, Eq)]
pub struct TitleMetadata(pub [u8; TITLE_METADATA_SIZE]);

impl Default for TitleMetadata {
    fn default() -> Self {
        Self([0; TITLE_METADATA_SIZE])
    }
}

impl TitleMetadata {
    /// `u8 TitleId[8]`
    const TITLE_ID: usize = 0x18C;
    /// `u8 PublicSaveSize[4]`
    const PUBLIC_SAVE_SIZE: usize = 0x19A;
    /// `u8 PrivateSaveSize[4]`
    const PRIVATE_SAVE_SIZE: usize = 0x19E;

    /// The first bytes of `data`, padded with zeros if it is short.
    #[must_use]
    pub fn from_bytes(data: &[u8]) -> Self {
        let mut tmd = Self::default();
        tmd.0.iter_mut().zip(data).for_each(|(byte, src)| *byte = *src);
        tmd
    }

    fn be32(&self, offset: usize) -> u32 {
        u32::from_be_bytes(*self.0[offset..].first_chunk().expect("inside the metadata"))
    }

    /// The content entry; there's always one or zero in practice.
    #[must_use]
    pub fn contents(&self) -> &[u8; TITLE_METADATA_CONTENT_SIZE] {
        self.0[CONTENTS..].first_chunk().expect("the last 36 bytes")
    }

    /// `Contents.GetVersion()`: the content ID, which names the `.app` file.
    #[must_use]
    pub fn content_version(&self) -> u32 {
        self.be32(CONTENTS)
    }

    #[must_use]
    pub fn has_public_save_data(&self) -> bool {
        self.public_save_size() != 0
    }

    #[must_use]
    pub fn has_private_save_data(&self) -> bool {
        self.private_save_size() != 0
    }

    #[must_use]
    pub fn public_save_size(&self) -> u32 {
        self.be32(Self::PUBLIC_SAVE_SIZE)
    }

    #[must_use]
    pub fn private_save_size(&self) -> u32 {
        self.be32(Self::PRIVATE_SAVE_SIZE)
    }

    #[must_use]
    pub fn category(&self) -> u32 {
        self.be32(Self::TITLE_ID)
    }

    /// The category as the bytes read little-endian.
    #[must_use]
    pub fn category_no_byteswap(&self) -> u32 {
        u32::from_le_bytes(*self.0[Self::TITLE_ID..].first_chunk().expect("inside the metadata"))
    }

    #[must_use]
    pub fn id(&self) -> u32 {
        self.be32(Self::TITLE_ID.wrapping_add(4))
    }

    /// The ID as the bytes read little-endian.
    #[must_use]
    pub fn id_no_byteswap(&self) -> u32 {
        let offset = Self::TITLE_ID.wrapping_add(4);
        u32::from_le_bytes(*self.0[offset..].first_chunk().expect("inside the metadata"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_are_big_endian_at_their_offsets() {
        let mut tmd = TitleMetadata::default();
        tmd.0[0x18C..0x194].copy_from_slice(&[0x00, 0x03, 0x00, 0x04, b'K', b'A', b'B', b'C']);
        tmd.0[0x19A..0x19E].copy_from_slice(&0x0004_0000_u32.to_be_bytes());
        tmd.0[CONTENTS..CONTENTS + 4].copy_from_slice(&[0, 0, 0, 7]);
        assert_eq!(tmd.category(), 0x0003_0004);
        assert_eq!(tmd.category_no_byteswap(), 0x0400_0300);
        assert_eq!(tmd.id(), 0x4B41_4243);
        assert_eq!(tmd.id_no_byteswap(), 0x4342_414B);
        assert!(tmd.has_public_save_data() && !tmd.has_private_save_data());
        assert_eq!(tmd.public_save_size(), 0x4_0000);
        assert_eq!(tmd.content_version(), 7);
    }
}
