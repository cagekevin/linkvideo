//! 素材引用形状。记录文件里只存引用与入队时的大小，不存文件内容。

use std::path::PathBuf;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Spec {
    pub source: Source,
    pub kind: MediaKind,
    pub size_at_admit: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Local(PathBuf),
    Url(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Image,
    Video,
    Audio,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum SourceRef<'a> {
    Local { path: &'a str },
    Url { url: &'a str },
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum SourceOwned {
    Local { path: String },
    Url { url: String },
}

impl Serialize for Source {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        use serde::ser::Error as _;

        match self {
            Self::Local(path) => {
                let path = path
                    .to_str()
                    .ok_or_else(|| S::Error::custom("素材路径不是 UTF-8"))?;
                SourceRef::Local { path }.serialize(serializer)
            }
            Self::Url(url) => SourceRef::Url { url }.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for Source {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(match SourceOwned::deserialize(deserializer)? {
            SourceOwned::Local { path } => Self::Local(PathBuf::from(path)),
            SourceOwned::Url { url } => Self::Url(url),
        })
    }
}
