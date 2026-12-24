//! Things the tests make up while they run; nothing of the kind is kept in the repository.
/// A password for a throwaway login, with the characters that break addresses and connection strings.
pub fn secret() -> String {
    use std::hash::{BuildHasher, Hasher};
    let n = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    format!("Aa1;/@?{n:016x}")
}
