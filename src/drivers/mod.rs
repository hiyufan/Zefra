mod shoes;
mod sing_box;
mod xray;

use crate::model::Node;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Driver {
    Xray,
    SingBox,
    Shoes,
}

#[derive(Serialize, PartialEq, Eq)]
pub struct Artifact {
    pub filename: &'static str,
    pub content: String,
}

impl Driver {
    pub fn binary(self) -> &'static str {
        self.check_command().0
    }

    pub fn check_command(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::Xray => ("xray", &["run", "-test", "-c"]),
            Self::SingBox => ("sing-box", &["check", "-c"]),
            Self::Shoes => ("shoes", &["check"]),
        }
    }

    pub fn config_suffix(self) -> &'static str {
        match self {
            Self::Xray | Self::SingBox => ".json",
            Self::Shoes => ".yaml",
        }
    }

    pub fn render(self, node: &Node) -> Result<Artifact, String> {
        let (filename, content) = match self {
            Self::Xray => ("xray.json", xray::render(node)),
            Self::SingBox => ("sing-box.json", sing_box::render(node)),
            Self::Shoes => ("config.yaml", shoes::render(node)),
        };
        Ok(Artifact {
            filename,
            content: content?,
        })
    }
}
