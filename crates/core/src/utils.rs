//! `Utils.cpp`

/// Copies `data` into a zero-filled buffer whose length is the next power of
/// two. Empty input gives `None`.
#[must_use]
pub fn pad_to_power_of_2(data: &[u8]) -> Option<Vec<u8>> {
    if data.is_empty() {
        return None;
    }
    let mut padded = data.to_vec();
    padded.resize(data.len().checked_next_power_of_two()?, 0);
    Some(padded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pads_with_zeros() {
        assert_eq!(pad_to_power_of_2(&[1, 2, 3, 4, 5]), Some(vec![1, 2, 3, 4, 5, 0, 0, 0]));
        assert_eq!(pad_to_power_of_2(&[1, 2]), Some(vec![1, 2]));
        assert_eq!(pad_to_power_of_2(&[]), None);
    }
}
