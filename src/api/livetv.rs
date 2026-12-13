// SPDX-License-Identifier: GPL-3.0-only
//! Live TV: channels, guide, recordings and timers (LiveTvApi.kt). Filled in with the Live TV screen.

#[allow(unused_imports)]
use super::{Client, Q};

impl Client {
    /// Channels with what's on now (the Home screen's "On TV now" row).
    pub async fn live_tv_channels(&self) -> anyhow::Result<Vec<super::models::Item>> {
        let q = Q::new()
            .s("userId", self.user()?)
            .s("addCurrentProgram", true)
            .s("enableImageTypes", "Primary")
            .s("sortBy", "SortName")
            .s("fields", "PrimaryImageAspectRatio,ChannelInfo");
        Ok(self.get::<super::models::ItemsResult>("LiveTv/Channels", &q).await?.items)
    }
}
