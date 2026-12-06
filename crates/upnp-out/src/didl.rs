//! DIDL-Lite metadata for the stream ("what is playing": title, kind).

use crate::xml::escape;

/// The metadata of a live radio-like stream.
pub fn radio(title: &str, uri: &str, mime: &str) -> String {
    format!(
        "<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\" xmlns:r=\"urn:schemas-rinconnetworks-com:metadata-1-0/\"><item id=\"-1\" parentID=\"-1\" restricted=\"true\"><dc:title>{}</dc:title><upnp:class>object.item.audioItem.audioBroadcast</upnp:class><res protocolInfo=\"http-get:*:{}:*\">{}</res></item></DIDL-Lite>",
        escape(title),
        escape(mime),
        escape(uri)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml;

    #[test]
    fn titles_with_special_characters_are_escaped_and_read_back() {
        let d = radio(
            "Rock & Roll <live> Über",
            "http://h:1/t/stream.mp3?a=1&b=2",
            "audio/mpeg",
        );
        let n = xml::parse(&d).expect("valid XML");
        let item = n.child("item").unwrap();
        assert_eq!(item.child_text("title"), Some("Rock & Roll <live> Über"));
        assert_eq!(
            item.child_text("class"),
            Some("object.item.audioItem.audioBroadcast")
        );
        let res = item.child("res").unwrap();
        assert_eq!(res.text, "http://h:1/t/stream.mp3?a=1&b=2");
        assert_eq!(res.attr("protocolInfo"), Some("http-get:*:audio/mpeg:*"));
    }
}
