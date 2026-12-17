use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub kind: String,
    pub video_id: String,
    pub url: String,
    #[serde(rename = "type")]
    pub track_type: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: String,
    pub dur: u64,
    pub img: String,
    pub img_large: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub starred: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "playlistItemID")]
    pub playlist_item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub station: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kbps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live: Option<bool>,
}

impl Track {
    pub fn new(video_id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            kind: "track".to_string(),
            video_id: video_id.into(),
            url: String::new(),
            track_type: String::new(),
            title: title.into(),
            artists: Vec::new(),
            album: String::new(),
            dur: 0,
            img: String::new(),
            img_large: String::new(),
            album_id: None,
            artist_id: None,
            starred: None,
            playlist_item_id: None,
            link: None,
            station: None,
            rating: None,
            kbps: None,
            live: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Album {
    #[serde(rename = "type")]
    pub item_type: String,
    pub id: String,
    pub name: String,
    pub sub: String,
    pub img: String,
    pub img_large: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Artist {
    #[serde(rename = "type")]
    pub item_type: String,
    pub id: String,
    pub name: String,
    pub sub: String,
    pub img: String,
    pub img_large: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub sub: String,
    pub img: String,
    pub own: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(rename = "type")]
    pub item_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sharing: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quick_mix: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub num: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShelfMore {
    pub id: String,
    pub params: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Shelf {
    pub title: String,
    pub items: Vec<Value>,
    pub more: Option<ShelfMore>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageResult {
    pub items: Vec<Value>,
    pub next: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub name: String,
    pub handle: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kept: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamInfo {
    pub url: String,
    pub hls: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kbps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    pub track: Track,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricsResult {
    pub source: String,
    pub track_name: String,
    pub artist_name: String,
    pub instrumental: bool,
    pub plain_lyrics: String,
    pub synced_lyrics: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentItem {
    pub id: String,
    pub ts: Option<i64>,
    pub user: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub likes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub likes_liked: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub liked: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub like_action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unlike_action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delete_action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mine: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replies: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NowPlayingInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub artist: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub img: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum MoveTarget {
    Direction(String),
    Before { before: Option<String> },
}

pub fn reorder_ids(order: &[String], ids: &[String], target: &MoveTarget) -> Result<Vec<String>, &'static str> {
    let pick: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
    if pick.is_empty() {
        return Ok(order.to_vec());
    }
    let chosen: Vec<String> = order.iter().filter(|x| pick.contains(x.as_str())).cloned().collect();
    if chosen.is_empty() {
        return Ok(order.to_vec());
    }
    let rest: Vec<String> = order.iter().filter(|x| !pick.contains(x.as_str())).cloned().collect();

    let next = match target {
        MoveTarget::Direction(dir) => match dir.as_str() {
            "top" => [chosen, rest].concat(),
            "bottom" => [rest, chosen].concat(),
            "up" => {
                let first = order.iter().position(|x| pick.contains(x.as_str())).unwrap_or(0);
                if first == 0 {
                    order.to_vec()
                } else {
                    let prev_id = &order[first - 1];
                    let at = rest.iter().position(|x| x == prev_id).unwrap_or(0);
                    let mut out = Vec::with_capacity(order.len());
                    out.extend_from_slice(&rest[..at]);
                    out.extend(chosen);
                    out.extend_from_slice(&rest[at..]);
                    out
                }
            }
            "down" => {
                let last = order.iter().rposition(|x| pick.contains(x.as_str())).unwrap_or(order.len() - 1);
                if last + 1 >= order.len() {
                    order.to_vec()
                } else {
                    let next_id = &order[last + 1];
                    let at = rest.iter().position(|x| x == next_id).map(|i| i + 1).unwrap_or(rest.len());
                    let mut out = Vec::with_capacity(order.len());
                    out.extend_from_slice(&rest[..at]);
                    out.extend(chosen);
                    out.extend_from_slice(&rest[at..]);
                    out
                }
            }
            _ => return Err("bad move"),
        },
        MoveTarget::Before { before } => {
            if let Some(b) = before {
                let at = rest.iter().position(|x| x == b).unwrap_or(rest.len());
                let mut out = Vec::with_capacity(order.len());
                out.extend_from_slice(&rest[..at]);
                out.extend(chosen);
                out.extend_from_slice(&rest[at..]);
                out
            } else {
                [rest, chosen].concat()
            }
        }
    };
    Ok(next)
}
