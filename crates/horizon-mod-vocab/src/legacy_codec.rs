//! Legacy ABI1 wire codecs, kept outside the `wire` module so the hot, frozen core-wire
//! source fingerprint does not change when a payload gains a typed legacy codec.
use crate::wire::{Wire, WireError};

/// A payload type whose older ABI 1 wire form is a distinct type (the `*V1` codecs used by
/// legacy ABI1 adapters). The host wrapper encodes/decodes through this trait rather than
/// hand-written text edits. `Option<T>` is provided: an absent legacy value stays absent.
pub trait LegacyCodec: Sized {
    /// The old ABI1 wire shape of this type.
    type Legacy: Wire;
    /// Encode `self` in the old shape.
    fn encode_legacy(&self) -> Self::Legacy;
    /// Decode an old-shape value into the current type.
    fn decode_legacy(legacy: Self::Legacy) -> Result<Self, WireError>;
}

impl<T: LegacyCodec> LegacyCodec for Option<T> {
    type Legacy = Option<T::Legacy>;
    fn encode_legacy(&self) -> Self::Legacy {
        self.as_ref().map(T::encode_legacy)
    }
    fn decode_legacy(legacy: Self::Legacy) -> Result<Self, WireError> {
        let mut out = None;
        for value in legacy {
            out = Some(T::decode_legacy(value)?);
        }
        Ok(out)
    }
}

impl<T: LegacyCodec> LegacyCodec for Vec<T> {
    type Legacy = Vec<T::Legacy>;
    fn encode_legacy(&self) -> Self::Legacy {
        self.iter().map(T::encode_legacy).collect()
    }
    fn decode_legacy(legacy: Self::Legacy) -> Result<Self, WireError> {
        legacy.into_iter().map(T::decode_legacy).collect()
    }
}

impl LegacyCodec for crate::EntityRenderState {
    type Legacy = crate::EntityRenderStateV1;
    fn encode_legacy(&self) -> Self::Legacy {
        crate::EntityRenderStateV1::from(self)
    }
    fn decode_legacy(legacy: Self::Legacy) -> Result<Self, WireError> {
        Ok(legacy.into())
    }
}

impl LegacyCodec for crate::CommandInvocation {
    type Legacy = crate::CommandInvocationV1;
    fn encode_legacy(&self) -> Self::Legacy {
        crate::CommandInvocationV1::from(self.clone())
    }
    fn decode_legacy(_legacy: Self::Legacy) -> Result<Self, WireError> {
        Err(WireError::Invalid(
            "CommandInvocationV1 is a request-only legacy shape",
        ))
    }
}

impl LegacyCodec for crate::RenderPipeline {
    type Legacy = crate::RenderPipelineV1;
    fn encode_legacy(&self) -> Self::Legacy {
        crate::RenderPipelineV1::from(self)
    }
    fn decode_legacy(legacy: Self::Legacy) -> Result<Self, WireError> {
        Ok(legacy.into())
    }
}

impl LegacyCodec for crate::ItemAttributeModifiers {
    type Legacy = crate::ItemAttributeModifiersV1;
    fn encode_legacy(&self) -> Self::Legacy {
        crate::ItemAttributeModifiersV1::from(self)
    }
    fn decode_legacy(legacy: Self::Legacy) -> Result<Self, WireError> {
        Ok(legacy.into())
    }
}

impl LegacyCodec for crate::Screen {
    type Legacy = crate::ScreenV1;
    fn encode_legacy(&self) -> Self::Legacy {
        crate::ScreenV1::from(self.clone())
    }
    fn decode_legacy(legacy: Self::Legacy) -> Result<Self, WireError> {
        Ok(legacy.into())
    }
}

impl LegacyCodec for crate::ToastKind {
    type Legacy = crate::ToastKind;
    fn encode_legacy(&self) -> Self::Legacy {
        if *self == crate::ToastKind::Mod {
            crate::ToastKind::Other
        } else {
            *self
        }
    }
    fn decode_legacy(legacy: Self::Legacy) -> Result<Self, WireError> {
        Ok(legacy)
    }
}

impl LegacyCodec for crate::TicketController {
    type Legacy = u32;
    fn encode_legacy(&self) -> Self::Legacy {
        self.slot()
    }
    fn decode_legacy(legacy: Self::Legacy) -> Result<Self, WireError> {
        crate::TicketController::from_slot(legacy)
            .ok_or(WireError::Invalid("unknown ticket controller"))
    }
}

impl LegacyCodec for crate::SoundPlay {
    type Legacy = crate::SoundPlayV1;
    fn encode_legacy(&self) -> Self::Legacy {
        crate::SoundPlayV1::from(self.clone())
    }
    fn decode_legacy(legacy: Self::Legacy) -> Result<Self, WireError> {
        Ok(legacy.into())
    }
}
