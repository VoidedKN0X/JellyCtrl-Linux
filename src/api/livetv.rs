// SPDX-License-Identifier: GPL-3.0-only
//! Live TV: channels, guide, recordings and scheduled recordings (LiveTvApi.kt).

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::library::LIST_FIELDS;
use super::models::{Item, ItemsResult};
use super::{Client, Q};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct TimerInfo {
    pub id: Option<String>,
    pub channel_id: Option<String>,
    pub channel_name: Option<String>,
    pub program_id: Option<String>,
    pub name: Option<String>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub status: Option<String>,
    pub series_timer_id: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct TimerInfoResult {
    pub items: Vec<TimerInfo>,
}

impl Client {
    /// Channels with what's on now.
    pub async fn live_tv_channels(&self) -> Result<Vec<Item>> {
        let q = Q::new()
            .s("userId", self.user()?)
            .s("addCurrentProgram", true)
            .s("enableImageTypes", "Primary")
            .s("sortBy", "SortName")
            .s("fields", "PrimaryImageAspectRatio,ChannelInfo");
        Ok(self.get::<ItemsResult>("LiveTv/Channels", &q).await?.items)
    }

    /// Programmes on `channel_ids` that end after `min_end_iso` and start before `max_start_iso`.
    pub async fn live_tv_programs(&self, channel_ids: &[String], min_end_iso: &str, max_start_iso: &str) -> Result<Vec<Item>> {
        let q = Q::new()
            .s("userId", self.user()?)
            .list("channelIds", channel_ids)
            .s("minEndDate", min_end_iso)
            .s("maxStartDate", max_start_iso)
            .s("sortBy", "StartDate")
            .s("fields", "Overview")
            .s("enableTotalRecordCount", false);
        Ok(self.get::<ItemsResult>("LiveTv/Programs", &q).await?.items)
    }

    pub async fn live_tv_recordings(&self) -> Result<Vec<Item>> {
        let q = Q::new().s("userId", self.user()?).list("fields", &LIST_FIELDS).s("enableImages", true);
        Ok(self.get::<ItemsResult>("LiveTv/Recordings", &q).await?.items)
    }

    pub async fn live_tv_timers(&self) -> Result<Vec<TimerInfo>> {
        Ok(self.get::<TimerInfoResult>("LiveTv/Timers", &Q::new()).await?.items)
    }

    /// Schedules a recording: the server hands back a timer filled in for the programme, posted back as is.
    pub async fn record_program(&self, program_id: &str) -> Result<()> {
        let defaults: Value = self.get("LiveTv/Timers/Defaults", &Q::new().s("programId", program_id)).await?;
        self.post_unit("LiveTv/Timers", &Q::new(), Some(&defaults)).await
    }

    pub async fn cancel_timer(&self, timer_id: &str) -> Result<()> {
        self.delete_unit(&format!("LiveTv/Timers/{timer_id}"), &Q::new()).await
    }

    pub async fn delete_recording(&self, id: &str) -> Result<()> {
        self.delete_unit(&format!("LiveTv/Recordings/{id}"), &Q::new()).await
    }
}
