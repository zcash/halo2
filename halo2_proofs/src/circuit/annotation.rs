//! Annotations describing what a circuit assignment means.
//!
//! A transcription backend needs to know what kind of thing an assignment represents:
//! the value type held by a cell, or the component a block of the layout belongs to.
//!
//! Every trait here is implemented for `str`, `&str`, `String`, and `Box<T>`.
//!
//! Annotations are evaluated lazily, inside a closure, so a richer annotation costs
//! nothing on paths that never call it.

use std::{borrow::Cow, fmt};

/// Describes a single cell assignment.
///
/// This covers advice cells, fixed cells, cells bound to a constant, cells bound to an
/// instance value, and lookup-table cells: they are all cells, and a backend that wants
/// to know what a cell holds asks the same question of each.
pub trait CellAnnotation {
    /// The human-readable name of the cell.
    fn as_str(&self) -> &str;

    /// The type of the value held by the cell, if the caller knows it.
    ///
    /// The default returns `None`, which leaves the cell opaque.
    fn cell_type(&self) -> Option<&str> {
        None
    }
}

impl CellAnnotation for str {
    fn as_str(&self) -> &str {
        self
    }
}

impl CellAnnotation for String {
    fn as_str(&self) -> &str {
        self.as_str()
    }
}

impl CellAnnotation for &str {
    fn as_str(&self) -> &str {
        self
    }
}

impl<T: CellAnnotation + ?Sized> CellAnnotation for Box<T> {
    fn as_str(&self) -> &str {
        (**self).as_str()
    }

    fn cell_type(&self) -> Option<&str> {
        (**self).cell_type()
    }
}

/// Describes a value that a region assigns across several cells.
///
/// The cells that hold a curve point, or the limbs of an integer, are assigned from
/// one value. This is not a cell: it says what the cells hold together, and each of
/// them has a [`CellAnnotation`] of its own.
pub trait CompositeAnnotation {
    /// The human-readable name of the value.
    fn as_str(&self) -> &str;

    /// The type of the value, if the caller names it.
    ///
    /// Two values of one shape, such as two pairs of field elements, need not be of
    /// one type: a name says which of them a value is. The default returns `None`,
    /// which leaves the value opaque.
    fn value_type(&self) -> Option<&str> {
        None
    }
}

impl CompositeAnnotation for str {
    fn as_str(&self) -> &str {
        self
    }
}

impl CompositeAnnotation for String {
    fn as_str(&self) -> &str {
        self.as_str()
    }
}

impl CompositeAnnotation for &str {
    fn as_str(&self) -> &str {
        self
    }
}

impl<T: CompositeAnnotation + ?Sized> CompositeAnnotation for Box<T> {
    fn as_str(&self) -> &str {
        (**self).as_str()
    }

    fn value_type(&self) -> Option<&str> {
        (**self).value_type()
    }
}

/// Describes the activation of a selector at a given offset.
///
/// This is not a cell: it records that a gate was turned on at an offset.
pub trait SelectorAnnotation {
    /// The human-readable name of the selector activation.
    fn as_str(&self) -> &str;
}

impl SelectorAnnotation for str {
    fn as_str(&self) -> &str {
        self
    }
}

impl SelectorAnnotation for String {
    fn as_str(&self) -> &str {
        self.as_str()
    }
}

impl SelectorAnnotation for &str {
    fn as_str(&self) -> &str {
        self
    }
}

impl<T: SelectorAnnotation + ?Sized> SelectorAnnotation for Box<T> {
    fn as_str(&self) -> &str {
        (**self).as_str()
    }
}

/// Describes a region: a group of cells the layouter places as a unit.
pub trait RegionAnnotation {
    /// The human-readable name of the region.
    fn as_str(&self) -> &str;
}

impl RegionAnnotation for str {
    fn as_str(&self) -> &str {
        self
    }
}

impl RegionAnnotation for String {
    fn as_str(&self) -> &str {
        self.as_str()
    }
}

impl RegionAnnotation for &str {
    fn as_str(&self) -> &str {
        self
    }
}

impl<T: RegionAnnotation + ?Sized> RegionAnnotation for Box<T> {
    fn as_str(&self) -> &str {
        (**self).as_str()
    }
}

/// Describes a namespace entered by a gadget.
///
/// Namespaces nest, and they are the only annotation kind that carries a
/// [`ComponentId`]: they are where a circuit says which component the regions beneath
/// them belong to.
pub trait NamespaceAnnotation {
    /// The human-readable name of the namespace.
    fn as_str(&self) -> &str;

    /// The component this namespace belongs to, if the caller identified one.
    ///
    /// The default returns `None`, which leaves the namespace as a plain nesting level.
    fn component(&self) -> Option<&ComponentId> {
        None
    }
}

impl NamespaceAnnotation for str {
    fn as_str(&self) -> &str {
        self
    }
}

impl NamespaceAnnotation for String {
    fn as_str(&self) -> &str {
        self.as_str()
    }
}

impl NamespaceAnnotation for &str {
    fn as_str(&self) -> &str {
        self
    }
}

impl<T: NamespaceAnnotation + ?Sized> NamespaceAnnotation for Box<T> {
    fn as_str(&self) -> &str {
        (**self).as_str()
    }

    fn component(&self) -> Option<&ComponentId> {
        (**self).component()
    }
}

/// Identifies the circuit component that opened a namespace.
///
/// A component is a grouping above regions: the gadget or sub-circuit that a block of
/// the layout belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ComponentId(Cow<'static, str>);

impl ComponentId {
    /// Constructs a component identifier from a name.
    pub fn new(name: impl Into<Cow<'static, str>>) -> Self {
        ComponentId(name.into())
    }

    /// Returns the component's name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ComponentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&'static str> for ComponentId {
    fn from(name: &'static str) -> Self {
        ComponentId(Cow::Borrowed(name))
    }
}

impl From<String> for ComponentId {
    fn from(name: String) -> Self {
        ComponentId(Cow::Owned(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_annotations_keep_their_name() {
        // `&str` and `str` both implement each trait, so name the trait explicitly
        // rather than relying on method resolution to pick one.
        assert_eq!(CellAnnotation::as_str("advice"), "advice");
        assert_eq!(CellAnnotation::as_str(&String::from("fixed")), "fixed");
        assert_eq!(RegionAnnotation::as_str("region"), "region");
        assert_eq!(SelectorAnnotation::as_str("selector"), "selector");
        assert_eq!(NamespaceAnnotation::as_str("namespace"), "namespace");
    }

    #[test]
    fn boxed_annotations_delegate() {
        let boxed: Box<dyn CellAnnotation> = Box::new(String::from("cell"));
        assert_eq!(boxed.as_str(), "cell");
        assert_eq!(boxed.cell_type(), None);
    }

    #[test]
    fn cell_annotation_can_carry_a_type() {
        struct Typed;

        impl CellAnnotation for Typed {
            fn as_str(&self) -> &str {
                "point"
            }

            fn cell_type(&self) -> Option<&str> {
                Some("EccPoint")
            }
        }

        let boxed: Box<dyn CellAnnotation> = Box::new(Typed);
        assert_eq!(boxed.as_str(), "point");
        assert_eq!(boxed.cell_type(), Some("EccPoint"));
    }

    #[test]
    fn namespace_annotation_can_carry_a_component() {
        struct Gadget(ComponentId);

        impl NamespaceAnnotation for Gadget {
            fn as_str(&self) -> &str {
                "sinsemilla"
            }

            fn component(&self) -> Option<&ComponentId> {
                Some(&self.0)
            }
        }

        let boxed: Box<dyn NamespaceAnnotation> = Box::new(Gadget(ComponentId::new("sinsemilla")));
        assert_eq!(boxed.as_str(), "sinsemilla");
        assert_eq!(
            boxed.component().map(ComponentId::as_str),
            Some("sinsemilla")
        );
    }
}
