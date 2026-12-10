use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Deserializer, Serializer, de::Error};

pub fn encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn decode(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}

pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&encode(bytes))
}

pub fn deserialize_exact<'de, D: Deserializer<'de>, const N: usize>(d: D) -> Result<Box<[u8; N]>, D::Error> {
    let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
    if text.len() != (4 * N).div_ceil(3) {
        return Err(D::Error::custom(format!("expected {N} bytes in base64url")));
    }
    let bytes = decode(&text).ok_or_else(|| D::Error::custom(format!("expected {N} bytes in base64url")))?;
    Ok(Box::new(bytes.try_into().map_err(|_| D::Error::custom(format!("expected {N} bytes in base64url")))?))
}

pub mod array {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer, const N: usize>(b: &[u8; N], s: S) -> Result<S::Ok, S::Error> {
        super::serialize(b, s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>, const N: usize>(d: D) -> Result<[u8; N], D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        super::decode(&text)
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| D::Error::custom(format!("expected {N} bytes in base64url")))
    }
}

pub mod vec {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(b: &[u8], s: S) -> Result<S::Ok, S::Error> {
        super::serialize(b, s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        super::decode(&text).ok_or_else(|| D::Error::custom("expected base64url"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_lengths_round_trip_and_anything_else_is_refused() {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct Five(#[serde(serialize_with = "ser", deserialize_with = "deserialize_exact")] Box<[u8; 5]>);
        #[expect(clippy::trivially_copy_pass_by_ref, reason = "serde's serialize_with hands the field by reference")]
        fn ser<S: Serializer>(b: &[u8; 5], s: S) -> Result<S::Ok, S::Error> {
            serialize(b, s)
        }
        let json = serde_json::to_string(&Five(Box::new([250, 251, 252, 253, 254]))).unwrap();
        assert_eq!(json, "\"-vv8_f4\"");
        assert_eq!(*serde_json::from_str::<Five>(&json).unwrap().0, [250, 251, 252, 253, 254]);
        for bad in ["\"-vv8_f\"", "\"-vv8_f4A\"", "\"+vv8/f4\"", "\"-vv8_f4=\""] {
            assert!(serde_json::from_str::<Five>(bad).is_err(), "{bad}");
        }
    }
}
