//! Avatar entry points retained for callers of the v13 database API.
use super::{Database, ProfileImage::Avatar, User};
use anyhow::Result;

pub fn avatar_path(key: u128) -> String {
    Avatar.path(key)
}

pub fn is_local_avatar(path: &str) -> bool {
    Avatar.matches(path)
}

impl Database {
    pub async fn discard_avatar(&self, id: i64, url: &str) -> Result<bool> {
        self.discard_image(Avatar, id, url).await
    }

    pub async fn stage_avatar(&self, user: &User, url: &str, jpeg: &[u8]) -> Result<bool> {
        self.stage_image(Avatar, user, url, jpeg).await
    }

    pub async fn avatar_image(&self, url: &str, viewer: Option<&User>) -> Result<Option<Vec<u8>>> {
        self.profile_image(Avatar, url, viewer).await
    }
}
