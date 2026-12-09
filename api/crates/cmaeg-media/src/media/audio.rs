/// An audio container a transcriber may accept, from the sniffed type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AudioContainer {
    Mp3,
    Mp4,
    M4a,
    Wav,
    Webm,
    Ogg,
    Flac,
}

impl AudioContainer {
    /// The container of a sniffed MIME type. AMR, QuickTime, Matroska and
    /// everything else no transcriber accepts are `None`.
    pub fn from_sniffed(mime: &str) -> Option<Self> {
        match mime {
            "audio/mpeg" => Some(Self::Mp3),
            "video/mp4" => Some(Self::Mp4),
            "audio/m4a" | "audio/mp4" => Some(Self::M4a),
            "audio/x-wav" | "audio/wav" => Some(Self::Wav),
            "video/webm" | "audio/webm" => Some(Self::Webm),
            "audio/ogg" | "audio/opus" => Some(Self::Ogg),
            "audio/x-flac" | "audio/flac" => Some(Self::Flac),
            _ => None,
        }
    }

    /// The format name speech-to-text APIs use.
    pub fn format(&self) -> &'static str {
        match self {
            Self::Mp3 => "mp3",
            Self::Mp4 => "mp4",
            Self::M4a => "m4a",
            Self::Wav => "wav",
            Self::Webm => "webm",
            Self::Ogg => "ogg",
            Self::Flac => "flac",
        }
    }

    /// The extension of the upload file name, `audio.<ext>`.
    pub fn extension(&self) -> &'static str {
        self.format()
    }

    /// The MIME type the upload is declared as.
    pub fn upload_mime(&self) -> &'static str {
        match self {
            Self::Mp3 => "audio/mpeg",
            Self::Mp4 => "video/mp4",
            Self::M4a => "audio/mp4",
            Self::Wav => "audio/wav",
            Self::Webm => "audio/webm",
            Self::Ogg => "audio/ogg",
            Self::Flac => "audio/flac",
        }
    }
}
