//! Server-to-client food sync (AppleSkin parity): a Horizon server sends the local player's
//! real food state plus the two world rules the client cannot read on its own, so food-value
//! overlays can show live saturation and exhaustion and suppress the health preview in
//! Peaceful or when natural regeneration is off.
//!
//! Vanilla's `SetHealth` carries food level and saturation only, and sends them only when
//! health or food changes or saturation crosses zero; it never carries exhaustion. This
//! channel is an optional engine declaration in the negotiated payload table
//! (docs/design/mod-api/typed-payloads.md): only a Horizon peer that offers it at [`VERSION`]
//! is sent anything, and a vanilla or older client keeps vanilla's `SetHealth` behaviour.
use crate::{
    Error, Result,
    buf::{Reader, Writer},
};

/// The custom payload channel, clientbound only: a client sends nothing back.
pub const CHANNEL: &str = "horizon:food_sync";
/// The channel's exact declaration version in the negotiated table.
pub const VERSION: &str = "1";

/// The real server food state and the two world rules that gate AppleSkin's health preview.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Message {
    pub saturation: f32,
    pub exhaustion: f32,
    pub peaceful: bool,
    pub natural_regeneration: bool,
}

fn checked(message: &Message) -> Result<()> {
    if !message.saturation.is_finite() || !(0.0..=20.0).contains(&message.saturation) {
        return Err(Error::new("food sync: saturation outside 0..=20"));
    }
    if !message.exhaustion.is_finite() || !(0.0..=40.0).contains(&message.exhaustion) {
        return Err(Error::new("food sync: exhaustion outside 0..=40"));
    }
    Ok(())
}

/// A message's payload; an error for values outside the wire contract.
pub fn encode(message: &Message) -> Result<Vec<u8>> {
    checked(message)?;
    let mut w = Writer::new();
    w.f32(message.saturation);
    w.f32(message.exhaustion);
    w.u8(u8::from(message.peaceful));
    w.u8(u8::from(message.natural_regeneration));
    Ok(w.data)
}

/// A payload's message; an error for a cut payload, out-of-range values, bad flags or
/// trailing bytes.
pub fn decode(data: &[u8]) -> Result<Message> {
    let mut r = Reader::new(data);
    let message = Message {
        saturation: r.f32()?,
        exhaustion: r.f32()?,
        peaceful: match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(Error::new("food sync: bad peaceful flag")),
        },
        natural_regeneration: match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(Error::new("food sync: bad natural_regeneration flag")),
        },
    };
    checked(&message)?;
    if r.remaining() > 0 {
        return Err(Error::new("food sync: trailing bytes"));
    }
    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(saturation: f32, exhaustion: f32, peaceful: bool, natural_regeneration: bool) -> Message {
        Message {
            saturation,
            exhaustion,
            peaceful,
            natural_regeneration,
        }
    }

    #[test]
    fn fields_round_trip_in_order() {
        let message = msg(7.5, 3.25, true, false);
        let bytes = encode(&message).unwrap();
        assert_eq!(bytes.len(), 10);
        assert_eq!(decode(&bytes).unwrap(), message);
        assert_eq!(decode(&encode(&msg(0.0, 0.0, false, true)).unwrap()).unwrap(), msg(0.0, 0.0, false, true));
    }

    #[test]
    fn invalid_values_and_flags_are_refused() {
        for bad in [
            msg(-0.1, 0.0, false, true),
            msg(20.1, 0.0, false, true),
            msg(f32::NAN, 0.0, false, true),
            msg(0.0, -0.1, false, true),
            msg(0.0, 40.1, false, true),
            msg(0.0, f32::INFINITY, false, true),
        ] {
            assert!(encode(&bad).is_err(), "encode {bad:?}");
        }
        let mut bytes = encode(&msg(1.0, 2.0, false, true)).unwrap();
        bytes[8] = 2;
        assert!(decode(&bytes).is_err());
        bytes[8] = 0;
        bytes[9] = 2;
        assert!(decode(&bytes).is_err());
    }

    #[test]
    fn cut_payload_and_trailing_bytes_are_refused() {
        let bytes = encode(&msg(3.0, 1.0, true, true)).unwrap();
        for cut in 0..bytes.len() {
            assert!(decode(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        let mut trailing = bytes;
        trailing.push(0);
        assert!(decode(&trailing).is_err());
    }
}
