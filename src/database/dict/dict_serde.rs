//! Serde support for [`Dict`]: a sequence of `(key, value)` pairs.

use std::{fmt, marker::PhantomData};

use serde::{
    de::{SeqAccess, Visitor},
    ser::SerializeSeq,
    Deserialize, Deserializer, Serialize, Serializer,
};

use crate::{database::dict_trait::DictType, Dict};

impl<K, V, T> Serialize for Dict<K, V, T>
where
    K: Serialize,
    V: Serialize,
{
    /// Serializes the dictionary as a sequence of `(key, value)` pairs.
    fn serialize<Ser>(
        &self,
        serializer: Ser,
    ) -> Result<Ser::Ok, Ser::Error>
    where
        Ser: Serializer,
    {
        let mut seq = serializer.serialize_seq(Some(self.len()))?;

        for (k, v) in self {
            seq.serialize_element(&(k, v))?;
        }

        seq.end()
    }
}

impl<'de, K, V, T> Deserialize<'de> for Dict<K, V, T>
where
    K: Deserialize<'de>,
    V: Deserialize<'de>,
    T: DictType<K> + Default,
{
    /// Deserializes a sequence of `(key, value)` pairs into a dictionary.
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        /// Visitor that builds a [`Dict`] from a sequence of pairs.
        struct DictVisitor<K, V, T>(PhantomData<(K, V, T)>);

        impl<'de, K, V, T> Visitor<'de> for DictVisitor<K, V, T>
        where
            K: Deserialize<'de>,
            V: Deserialize<'de>,
            T: DictType<K> + Default,
        {
            /// The dictionary produced by the visitor.
            type Value = Dict<K, V, T>;

            /// Describes the expected input format.
            fn expecting(
                &self,
                f: &mut fmt::Formatter,
            ) -> fmt::Result {
                write!(f, "sequence of (key, value) pairs")
            }

            /// Builds a dictionary from a sequence of key-value pairs.
            fn visit_seq<A>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut dict = Dict::with_type(T::default());

                while let Some((k, v)) = seq.next_element::<(K, V)>()? {
                    dict.insert(k, v).map_err(serde::de::Error::custom)?;
                }

                Ok(dict)
            }
        }

        deserializer.deserialize_seq(DictVisitor(PhantomData))
    }
}
