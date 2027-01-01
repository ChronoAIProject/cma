//! Borrowed sizing for the pinned schema's owned containers and decode scratch.
use super::acp_typed_policy::*;
use super::acp_write_policy::MAX_FRAME_BYTES;
use agent_client_protocol_schema::v1 as schema;
use serde_json::Value;

pub use super::acp_typed_policy::MAX_NODES;
// Each sequence element contributes one node and each map pair two.
// formal: no decision — Return the exact fixed maximum shape.
pub fn maximum_shape() -> Shape {
    Shape {
        nodes: MAX_NODES,
        string_bytes: MAX_FRAME_BYTES,
        sequence_slots: 4 * MAX_NODES,
        map_entries: 0,
        buffered_slots: 4 * MAX_NODES,
    }
}

#[derive(Default)]
pub struct Shape {
    pub nodes: usize,
    pub string_bytes: usize,
    sequence_slots: usize,
    map_entries: usize,
    buffered_slots: usize,
}

impl Shape {
    // formal: blocked — Walk the actual Serialize implementation without building a Value. | Serde Serialize | Count each visited node, depth, strings and container slots. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    pub fn serialized(value: &impl serde::Serialize) -> SizedResult<Self> {
        let mut counter = SerializedShape {
            shape: Self::default(),
            depth: 0,
        };
        value.serialize(&mut counter).map_err(|_| SizingError)?;
        Ok(counter.shape)
    }

    // formal: blocked — Visit the original borrowed JSON tree. | Serde JSON Value | Count the original actual layout without allocating another tree. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    pub fn inspect(value: &Value) -> SizedResult<Self> {
        let mut shape = Self::default();
        shape.visit(value, 0)?;
        Ok(shape)
    }

    // formal: blocked — Traverse the original JSON tree and preserve its ordered slot and string counts. | Serde JSON Value | Check nodes and depth at entry, count each key and walk each actual child. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn visit(&mut self, value: &Value, depth: usize) -> SizedResult<()> {
        self.nodes = add(self.nodes, 1)?;
        if !typed_shape_allowed(self.nodes, depth) {
            return Err(SizingError);
        }
        match value {
            Value::String(value) => self.string_bytes = add(self.string_bytes, value.len())?,
            Value::Array(values) => {
                // Vec's initial four slots and doubling can coexist with the old
                // allocation. Empty arrays contribute no slots.
                self.sequence_slots = add(self.sequence_slots, growth(values.len(), 2)?)?;
                self.buffered_slots = add(self.buffered_slots, growth(values.len(), 3)?)?;
                for value in values {
                    self.visit(value, depth + 1)?;
                }
            }
            Value::Object(values) => {
                self.map_entries = add(self.map_entries, values.len())?;
                self.buffered_slots =
                    add(self.buffered_slots, mul(growth(values.len(), 3)?, 2)?)?;
                for (key, value) in values {
                    self.nodes = add(self.nodes, 1)?;
                    self.string_bytes = add(self.string_bytes, key.len())?;
                    self.visit(value, depth + 1)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    // formal: core — Preserve the actual retained layout arithmetic. | hosted::acp_typed_policy::typed_layout_mul
    pub fn retained_terms(&self) -> SizedResult<[usize; 4]> {
        // A BTree node has at most eleven key/value pairs and twelve edges.
        // Charging one whole node per input entry also covers sparse maps and
        // internal nodes; keys and string payloads are counted separately.
        let map_node = 11 * size_of::<(String, Value)>() + 14 * size_of::<usize>();
        Ok([
            self.string_bytes,
            mul(self.map_entries, map_node)?,
            mul(self.sequence_slots, largest_element())?,
            mul(self.nodes, 3 * size_of::<usize>())?, // Arc<str> headers/alignment.
        ])
    }

    // formal: core — Preserve the actual decoder overlap arithmetic. | hosted::acp_typed_policy::typed_layout_mul
    pub fn working_terms(&self) -> SizedResult<[usize; 3]> {
        // Serde's Content variants are at most a Vec/String plus discriminant
        // and scalar alignment. Schema 1.11's longest buffering path is:
        // update tag, config DefaultOnError, VecSkipError, flattened kind,
        // kind tag, options union, grouped DefaultOnError, VecSkipError,
        // and option metadata DefaultOnError. Each of these nine layers may
        // retain Content vectors. buffered_slots covers old plus doubled new
        // capacity, the initial four slots, and both members of map pairs.
        // Union candidates run sequentially; typed output/Arc conversions can
        // overlap a candidate and therefore have their own allowances below.
        let content = typed_peak(size_of::<Value>(), size_of::<String>()) + 2 * size_of::<usize>();
        Ok([
            mul(self.buffered_slots, 9 * content)?,
            mul(self.string_bytes, 2)?,
            mul(self.sequence_slots, largest_element())?,
        ])
    }
}

// formal: core — Compare every original schema element size. | hosted::acp_typed_policy::typed_peak
pub fn largest_element() -> usize {
    // Every owned sequence element reachable from SessionUpdate, permissions
    // and prompt results in schema 1.11. Root inline storage is charged separately.
    [
        size_of::<schema::ContentBlock>(),
        size_of::<schema::ToolCallContent>(),
        size_of::<schema::ToolCallLocation>(),
        size_of::<schema::PermissionOption>(),
        size_of::<schema::PlanEntry>(),
        size_of::<schema::AvailableCommand>(),
        size_of::<schema::SessionConfigOption>(),
        size_of::<schema::SessionConfigSelectOption>(),
        size_of::<schema::SessionConfigSelectGroup>(),
        size_of::<schema::Role>(),
        size_of::<Value>(),
    ]
    .into_iter()
    .fold(0, typed_peak)
}

// formal: core — Preserve checked addition and map the refusal. | hosted::acp_typed_policy::typed_layout_add
fn add(a: usize, b: usize) -> SizedResult<usize> {
    typed_layout_add(a, b).ok_or(SizingError)
}
// formal: core — Preserve checked multiplication and map the refusal. | hosted::acp_typed_policy::typed_layout_mul
fn mul(a: usize, b: usize) -> SizedResult<usize> {
    typed_layout_mul(a, b).ok_or(SizingError)
}
// formal: core — Preserve empty and nonempty growth charges. | hosted::acp_typed_policy::typed_growth_slots
fn growth(length: usize, factor: usize) -> SizedResult<usize> {
    typed_growth_slots(length, factor).ok_or(SizingError)
}

// Run the same Serialize implementation as to_value without creating its tree.
// Four slots per sequence item bound minimum Vec capacity and old/new growth;
// map pairs need two Content slots each. This also admits JSON built from typed
// input before a Value exists for the borrowed preflight above.
struct SerializedShape {
    shape: Shape,
    depth: usize,
}

#[derive(Debug)]
pub struct SizingError;
impl std::fmt::Display for SizingError {
    // formal: no decision — Format the original fixed diagnostic.
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("serialized ingress exceeds its layout bound")
    }
}
impl std::error::Error for SizingError {}
impl serde::ser::Error for SizingError {
    // formal: no decision — Return the original serialization refusal.
    fn custom<T: std::fmt::Display>(_: T) -> Self {
        Self
    }
}
type SizedResult<T> = Result<T, SizingError>;

impl SerializedShape {
    // formal: core — Check the actual updated count and depth. | hosted::acp_typed_policy::typed_shape_allowed
    fn node(&mut self) -> SizedResult<()> {
        self.shape.nodes += 1;
        if !typed_shape_allowed(self.shape.nodes, self.depth) {
            return Err(SizingError);
        }
        Ok(())
    }
    // formal: core — Check the actual accumulated string bytes. | hosted::acp_typed_policy::typed_string_allowed
    fn string(&mut self, bytes: usize) -> SizedResult<()> {
        self.node()?;
        self.shape.string_bytes = add(self.shape.string_bytes, bytes)?;
        if !typed_string_allowed(self.shape.string_bytes, MAX_FRAME_BYTES) {
            return Err(SizingError);
        }
        Ok(())
    }
    // formal: no decision — Open the original container after the node check.
    fn container(&mut self) -> SizedResult<SerializedContainer<'_>> {
        self.node()?;
        self.depth += 1;
        Ok(SerializedContainer {
            counter: self,
            levels: 1,
        })
    }
    // formal: blocked — Count the original externally tagged variant. | Serde serialization | Retain the key and nested container depths. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn variant(&mut self, name: &str) -> SizedResult<SerializedContainer<'_>> {
        let mut map = self.container()?;
        map.key(name)?;
        map.counter.node()?;
        map.counter.depth += 1;
        map.levels += 1;
        Ok(map)
    }
}

struct SerializedContainer<'a> {
    counter: &'a mut SerializedShape,
    levels: usize,
}
impl SerializedContainer<'_> {
    // formal: blocked — Charge the original item slots and serialize the item. | Serde Serialize | Charge four slots before the actual item. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn item<T: serde::Serialize + ?Sized>(&mut self, value: &T) -> SizedResult<()> {
        self.counter.shape.sequence_slots += 4;
        self.counter.shape.buffered_slots += 4;
        value.serialize(&mut *self.counter)
    }
    // formal: blocked — Charge the original map entry and serialize its key. | Serde Serialize | Charge both key and value buffer slots before the actual key. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn key<T: serde::Serialize + ?Sized>(&mut self, key: &T) -> SizedResult<()> {
        self.counter.shape.map_entries += 1;
        self.counter.shape.buffered_slots += 8;
        key.serialize(&mut *self.counter)
    }
    // formal: blocked — Serialize the key before its original value. | Serde Serialize | Preserve the key/value order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn field<T: serde::Serialize + ?Sized>(&mut self, key: &str, value: &T) -> SizedResult<()> {
        self.key(key)?;
        value.serialize(&mut *self.counter)
    }
    // formal: no decision — Restore the original container depth.
    fn finish(self) -> SizedResult<()> {
        self.counter.depth -= self.levels;
        Ok(())
    }
}

macro_rules! count_scalar {
    ($($method:ident: $ty:ty),* $(,)?) => {$(
        // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
        fn $method(self, _: $ty) -> SizedResult<()> {
            // Numeric/bool map keys are formatted as short owned strings by
            // serde_json. Counting this for scalar values too is conservative.
            self.string(40)
        }
    )*};
}
impl<'a> serde::Serializer for &'a mut SerializedShape {
    type Ok = ();
    type Error = SizingError;
    type SerializeSeq = SerializedContainer<'a>;
    type SerializeTuple = SerializedContainer<'a>;
    type SerializeTupleStruct = SerializedContainer<'a>;
    type SerializeTupleVariant = SerializedContainer<'a>;
    type SerializeMap = SerializedContainer<'a>;
    type SerializeStruct = SerializedContainer<'a>;
    type SerializeStructVariant = SerializedContainer<'a>;
    count_scalar!(serialize_bool: bool, serialize_i8: i8, serialize_i16: i16,
        serialize_i32: i32, serialize_i64: i64, serialize_i128: i128,
        serialize_u8: u8, serialize_u16: u16, serialize_u32: u32,
        serialize_u64: u64, serialize_u128: u128, serialize_f32: f32, serialize_f64: f64);
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_char(self, value: char) -> SizedResult<()> {
        self.string(value.len_utf8())
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_str(self, value: &str) -> SizedResult<()> {
        self.string(value.len())
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_bytes(self, value: &[u8]) -> SizedResult<()> {
        use serde::ser::SerializeSeq;
        let mut sequence = self.serialize_seq(Some(value.len()))?;
        for byte in value {
            sequence.serialize_element(byte)?;
        }
        sequence.end()
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_none(self) -> SizedResult<()> {
        self.node()
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_some<T: serde::Serialize + ?Sized>(self, value: &T) -> SizedResult<()> {
        value.serialize(self)
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_unit(self) -> SizedResult<()> {
        self.node()
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_unit_struct(self, _: &'static str) -> SizedResult<()> {
        self.node()
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_unit_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
    ) -> SizedResult<()> {
        self.string(variant.len())
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_newtype_struct<T: serde::Serialize + ?Sized>(
        self,
        _: &'static str,
        value: &T,
    ) -> SizedResult<()> {
        value.serialize(self)
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_newtype_variant<T: serde::Serialize + ?Sized>(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        value: &T,
    ) -> SizedResult<()> {
        let mut map = self.container()?;
        map.field(variant, value)?;
        map.finish()
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_seq(self, _: Option<usize>) -> SizedResult<Self::SerializeSeq> {
        self.container()
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_tuple(self, _: usize) -> SizedResult<Self::SerializeTuple> {
        self.container()
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_tuple_struct(
        self,
        _: &'static str,
        _: usize,
    ) -> SizedResult<Self::SerializeTupleStruct> {
        self.container()
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_tuple_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> SizedResult<Self::SerializeTupleVariant> {
        self.variant(variant)
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_map(self, _: Option<usize>) -> SizedResult<Self::SerializeMap> {
        self.container()
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_struct(self, _: &'static str, _: usize) -> SizedResult<Self::SerializeStruct> {
        self.container()
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_struct_variant(
        self,
        _: &'static str,
        _: u32,
        variant: &'static str,
        _: usize,
    ) -> SizedResult<Self::SerializeStructVariant> {
        self.variant(variant)
    }
    // formal: blocked — Count the original formatted string without allocating its rendering. | fmt::Write and Serde | Count every actual write and charge original growth before string bound. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn collect_str<T: std::fmt::Display + ?Sized>(self, value: &T) -> SizedResult<()> {
        struct Length(usize);
        impl std::fmt::Write for Length {
            // formal: core — Apply exact checked length addition before retaining the count. | hosted::acp_typed_policy::typed_layout_add
            fn write_str(&mut self, text: &str) -> std::fmt::Result {
                self.0 = typed_layout_add(self.0, text.len()).ok_or(std::fmt::Error)?;
                Ok(())
            }
        }
        use std::fmt::Write;
        let mut length = Length(0);
        write!(&mut length, "{value}").map_err(|_| SizingError)?;
        // collect_str can grow a String before transferring it into Value.
        self.string(mul(length.0, 3)?)
    }
}
macro_rules! count_sequence {
    ($trait:ident, $method:ident) => {
        impl serde::ser::$trait for SerializedContainer<'_> {
            type Ok = ();
            type Error = SizingError;
            // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
            fn $method<T: serde::Serialize + ?Sized>(&mut self, value: &T) -> SizedResult<()> {
                self.item(value)
            }
            // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
            fn end(self) -> SizedResult<()> {
                self.finish()
            }
        }
    };
}
count_sequence!(SerializeSeq, serialize_element);
count_sequence!(SerializeTuple, serialize_element);
count_sequence!(SerializeTupleStruct, serialize_field);
count_sequence!(SerializeTupleVariant, serialize_field);
impl serde::ser::SerializeMap for SerializedContainer<'_> {
    type Ok = ();
    type Error = SizingError;
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_key<T: serde::Serialize + ?Sized>(&mut self, key: &T) -> SizedResult<()> {
        self.key(key)
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn serialize_value<T: serde::Serialize + ?Sized>(&mut self, value: &T) -> SizedResult<()> {
        value.serialize(&mut *self.counter)
    }
    // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
    fn end(self) -> SizedResult<()> {
        self.finish()
    }
}
macro_rules! count_fields {
    ($trait:ident) => {
        impl serde::ser::$trait for SerializedContainer<'_> {
            type Ok = ();
            type Error = SizingError;
            // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
            fn serialize_field<T: serde::Serialize + ?Sized>(
                &mut self,
                key: &'static str,
                value: &T,
            ) -> SizedResult<()> {
                self.field(key, value)
            }
            // formal: blocked — Perform the original Serde shape observation. | Serde Serializer | Preserve its original count, traversal and finish order. | acp_typed_policy::real_shape_retains_its_node_depth_and_string_limits
            fn end(self) -> SizedResult<()> {
                self.finish()
            }
        }
    };
}
count_fields!(SerializeStruct);
count_fields!(SerializeStructVariant);
