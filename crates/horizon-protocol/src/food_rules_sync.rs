//! Food rules sync (NCLR #49): a player's [`FoodRules`], sent by a Horizon server to the
//! Horizon clients whose player they govern, so the food bar, the client's eating
//! prediction and its food queries use the server's maximum, thresholds and peaceful cap.
//!
//! A payload is the five rules in field order: the maximum food level and the saturated
//! regeneration minimum as VarInts, the sprint threshold and the peaceful saturation cap as
//! floats, and the natural regeneration minimum as a VarInt. The channel is an optional
//! engine declaration in the negotiated payload table (docs/design/mod-api/typed-payloads.md):
//! only a peer that offers it at [`VERSION`] is sent anything, and a peer that does not (a
//! vanilla client, or an older Horizon build) keeps the default vanilla rules.
use {
    crate::{
        Error, Result,
        buf::{Reader, Writer},
    },
    horizon_world::food::FoodRules,
};

/// The custom payload channel, clientbound only: a client sends nothing back.
pub const CHANNEL: &str = "horizon:food_rules";
/// The channel's exact declaration version in the negotiated table.
pub const VERSION: &str = "1";

/// One player's food rules as they travel: the message is the five rules themselves.
pub type Message = FoodRules;

/// The wire contract both ends enforce: a maximum in `1..=20`, finite thresholds and
/// peaceful cap, and thresholds and cap in `0..=20`. The server never sends rules the
/// client would discard, and the client never keeps rules the server could not have sent.
fn checked(rules: &Message) -> Result<()> {
    if rules.is_valid() {
        Ok(())
    } else {
        Err(Error::new(format!(
            "food rules sync: rules outside the wire contract: {rules:?}"
        )))
    }
}

/// A message's payload; an error for rules outside the wire contract.
pub fn encode(message: &Message) -> Result<Vec<u8>> {
    checked(message)?;
    let mut w = Writer::new();
    w.varint(message.max_level);
    w.f32(message.sprint_threshold);
    w.varint(message.saturated_regen_min_food);
    w.varint(message.natural_regen_min_food);
    w.f32(message.peaceful_saturation_cap);
    Ok(w.data)
}

/// A payload's message; an error for a cut payload, rules outside the wire contract or
/// trailing bytes.
pub fn decode(data: &[u8]) -> Result<Message> {
    let mut r = Reader::new(data);
    let message = Message {
        max_level: r.varint()?,
        sprint_threshold: r.f32()?,
        saturated_regen_min_food: r.varint()?,
        natural_regen_min_food: r.varint()?,
        peaceful_saturation_cap: r.f32()?,
    };
    checked(&message)?;
    if r.remaining() > 0 {
        return Err(Error::new("food rules sync: trailing bytes"));
    }
    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(max_level: i32, sprint_threshold: f32, sat: i32, natural: i32, cap: f32) -> Message {
        Message {
            max_level,
            sprint_threshold,
            saturated_regen_min_food: sat,
            natural_regen_min_food: natural,
            peaceful_saturation_cap: cap,
        }
    }

    /// The five fields without `encode`'s checks, so the reader is tested against bytes a
    /// peer could forge rather than only against what this writer accepts.
    fn raw(max_level: i32, sprint_threshold: f32, sat: i32, natural: i32, cap: f32) -> Vec<u8> {
        let mut w = Writer::new();
        w.varint(max_level);
        w.f32(sprint_threshold);
        w.varint(sat);
        w.varint(natural);
        w.f32(cap);
        w.data
    }

    /// A rule set's fields keep their wire order, and every valid value reads back as sent.
    #[test]
    fn the_five_fields_are_in_order_and_round_trip() {
        let custom = rules(6, 4.5, 6, 5, 3.5);
        let bytes = encode(&custom).unwrap();
        assert_eq!(
            bytes,
            [
                6, // max_level
                0x40, 0x90, 0x00, 0x00, // 4.5f32
                6,    // saturated_regen_min_food
                5,    // natural_regen_min_food
                0x40, 0x60, 0x00, 0x00, // 3.5f32
            ]
        );
        assert_eq!(decode(&bytes).unwrap(), custom);
        let vanilla = Message::default();
        assert_eq!(decode(&encode(&vanilla).unwrap()).unwrap(), vanilla);
        // The ends of the contract: the smallest maximum, and every upper bound at 20.
        for edge in [rules(1, 0.0, 0, 0, 0.0), rules(20, 20.0, 20, 20, 20.0)] {
            assert_eq!(decode(&encode(&edge).unwrap()).unwrap(), edge);
        }
    }

    /// Rules outside the wire contract are refused when written and when read, so no
    /// out-of-range value reaches either side's `FoodData`.
    #[test]
    fn rules_outside_the_wire_contract_are_refused_by_both_ends() {
        let invalid = [
            rules(0, 6.0, 20, 18, 20.0),
            rules(21, 6.0, 20, 18, 20.0),
            rules(-1, 6.0, 20, 18, 20.0),
            rules(20, -0.5, 20, 18, 20.0),
            rules(20, 20.5, 20, 18, 20.0),
            rules(20, f32::NAN, 20, 18, 20.0),
            rules(20, f32::INFINITY, 20, 18, 20.0),
            rules(20, 6.0, -1, 18, 20.0),
            rules(20, 6.0, 21, 18, 20.0),
            rules(20, 6.0, 20, -1, 20.0),
            rules(20, 6.0, 20, 21, 20.0),
            rules(20, 6.0, 20, 18, -0.25),
            rules(20, 6.0, 20, 18, 20.25),
            rules(20, 6.0, 20, 18, f32::NAN),
            rules(20, 6.0, 20, 18, f32::NEG_INFINITY),
        ];
        for invalid in invalid {
            assert!(encode(&invalid).is_err(), "encode {invalid:?}");
            let forged = raw(
                invalid.max_level,
                invalid.sprint_threshold,
                invalid.saturated_regen_min_food,
                invalid.natural_regen_min_food,
                invalid.peaceful_saturation_cap,
            );
            assert!(decode(&forged).is_err(), "decode {invalid:?}");
        }
    }

    /// A cut payload and trailing bytes are refused, not read as zeroes.
    #[test]
    fn a_cut_payload_and_trailing_bytes_are_refused() {
        let bytes = encode(&rules(6, 4.5, 6, 5, 3.5)).unwrap();
        for cut in 0..bytes.len() {
            assert!(decode(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        let mut trailing = bytes;
        trailing.push(0);
        assert!(decode(&trailing).is_err(), "trailing byte");
        // A valid prefix followed by a whole other message's bytes is still trailing data.
        trailing.extend([0u8; 16]);
        assert!(decode(&trailing).is_err(), "trailing bytes");
    }
}
