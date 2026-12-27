//! Names that the construction of a binary circuit gives to its parts.
//!
//! A builder records them only after [`BinaryCircuitBuilder::with_annotations`].
//! Any other builder drops each name without evaluating it, as the provers and
//! the verifiers of a circuit drop the names that its regions and its cells
//! take. A name never allocates a slot, a gate, or a derived form, and nothing
//! that a proof depends on covers it.
//!
//! Names are grouped by namespace, as the names of an arithmetic circuit are
//! grouped by the namespaces of its layouter. A namespace holds whatever is
//! built between entering it and leaving it. Within one, wires are named
//! either as inputs of the namespace, as the arguments of the operation that
//! enters it are, or as built in it.

use super::{BinaryCircuitBuilder, BinaryWire, Wire};

/// How much of a circuit had been built when a name was recorded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Mark {
    pub(crate) slots: usize,
    pub(crate) derived: usize,
    pub(crate) gates: usize,
    pub(crate) additions: usize,
    pub(crate) bindings: usize,
}

/// A name, in the order in which the construction gave it.
#[derive(Clone, Debug)]
pub(crate) enum Event {
    /// The construction entered a namespace.
    Enter { name: String, at: Mark },
    /// The construction left the namespace that it entered last.
    Exit { at: Mark },
    /// The construction named a sequence of wires. Each is a constant and the
    /// wires whose XOR with it is the value.
    ///
    /// With `word`, the sequence is an array of words of that many wires each.
    /// With `input`, the wires are an input of the namespace; otherwise they
    /// were built in it.
    Wires {
        name: String,
        at: Mark,
        bits: Vec<(bool, Vec<Wire>)>,
        word: Option<usize>,
        input: bool,
    },
}

/// Every name that the construction of a circuit gave.
#[derive(Clone, Debug, Default)]
pub(crate) struct Annotations {
    pub(crate) events: Vec<Event>,
}

impl BinaryCircuitBuilder {
    /// Record the names that the construction gives, for developer tooling.
    ///
    /// The circuit that [`Self::build`] returns has the same slots, gates,
    /// derived forms, word additions, and bindings as it has without this call.
    pub fn with_annotations(mut self) -> Self {
        self.circuit.annotations = Some(Annotations::default());
        self
    }

    fn mark(&self) -> Mark {
        Mark {
            slots: self.circuit.bits,
            derived: self.circuit.derived.len(),
            gates: self.circuit.gates.len(),
            additions: self.circuit.additions.len(),
            bindings: self.circuit.bindings.len(),
        }
    }

    /// Enter a namespace, which holds whatever is built until the matching
    /// [`Self::pop_namespace`]: inputs, gates, derived forms, word additions,
    /// bindings, named wires, and further namespaces.
    ///
    /// `name` is evaluated only by a builder that records annotations.
    pub fn push_namespace<NR, N>(&mut self, name: N)
    where
        NR: Into<String>,
        N: FnOnce() -> NR,
    {
        let at = self.mark();
        if let Some(annotations) = &mut self.circuit.annotations {
            annotations.events.push(Event::Enter {
                name: name().into(),
                at,
            });
        }
    }

    /// Leave the namespace that was entered last.
    pub fn pop_namespace(&mut self) {
        let at = self.mark();
        if let Some(annotations) = &mut self.circuit.annotations {
            annotations.events.push(Event::Exit { at });
        }
    }

    /// Name a sequence of wires that the current namespace builds, whether or
    /// not they needed a gate.
    ///
    /// `name` is evaluated only by a builder that records annotations, and only
    /// such a builder reads `wires`.
    pub fn annotate_wires<NR, N>(&mut self, name: N, wires: &[BinaryWire])
    where
        NR: Into<String>,
        N: FnOnce() -> NR,
    {
        if self.records_annotations() {
            self.annotate_bits(name().into(), Self::bits_of(wires), None, false);
        }
    }

    /// Name a sequence of wires that is an input of the current namespace: an
    /// argument of the operation that enters the namespace.
    ///
    /// `name` is evaluated only by a builder that records annotations, and only
    /// such a builder reads `wires`.
    pub fn annotate_input_wires<NR, N>(&mut self, name: N, wires: &[BinaryWire])
    where
        NR: Into<String>,
        N: FnOnce() -> NR,
    {
        if self.records_annotations() {
            self.annotate_bits(name().into(), Self::bits_of(wires), None, true);
        }
    }

    pub(super) fn bits_of(wires: &[BinaryWire]) -> Vec<(bool, Vec<Wire>)> {
        wires
            .iter()
            .map(|wire| (wire.value.constant, wire.value.wires.clone()))
            .collect()
    }

    /// Whether this builder records annotations.
    pub(super) fn records_annotations(&self) -> bool {
        self.circuit.annotations.is_some()
    }

    /// The number of names that the construction has given so far.
    pub(crate) fn annotation_count(&self) -> usize {
        self.circuit
            .annotations
            .as_ref()
            .map_or(0, |annotations| annotations.events.len())
    }

    /// Name a sequence of bits, each a constant and the wires whose XOR with it
    /// is the bit, as an input of the current namespace or as built in it. A builder
    /// that records no annotations does nothing, and an empty name names
    /// nothing.
    pub(super) fn annotate_bits(
        &mut self,
        name: String,
        bits: Vec<(bool, Vec<Wire>)>,
        word: Option<usize>,
        input: bool,
    ) {
        // An empty name names nothing, as an empty annotation of a cell does.
        if name.is_empty() {
            return;
        }
        let at = self.mark();
        if let Some(annotations) = &mut self.circuit.annotations {
            annotations.events.push(Event::Wires {
                name,
                at,
                bits,
                word,
                input,
            });
        }
    }
}

#[cfg(test)]
pub(super) fn names(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .map(|event| match event {
            Event::Enter { name, .. } => format!("enter {name}"),
            Event::Exit { .. } => "exit".into(),
            Event::Wires {
                name, bits, input, ..
            } => format!(
                "{name}: {}{}",
                bits.len(),
                if *input { ", input" } else { "" }
            ),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::binary::BinaryCircuit;

    /// Builds one circuit with and without recording its names.
    fn build(builder: BinaryCircuitBuilder) -> BinaryCircuit {
        let mut builder = builder;
        let inputs: Vec<_> = (0..4).map(|_| builder.input().unwrap()).collect();
        builder.annotate_wires(|| "inputs", &inputs);
        builder.push_namespace(|| "and then xor");
        let product = builder.and(&inputs[0], &inputs[1]).unwrap();
        builder.annotate_input_wires(|| "left", std::slice::from_ref(&inputs[0]));
        let sum = builder.derive(product.xor(&inputs[2]).unwrap()).unwrap();
        builder.annotate_wires(|| "sum", std::slice::from_ref(&sum));
        builder.pop_namespace();
        builder.assign(sum, None).unwrap();
        builder.build()
    }

    #[test]
    fn annotations_change_nothing_that_a_proof_depends_on() {
        let plain = build(BinaryCircuitBuilder::new());
        let named = build(BinaryCircuitBuilder::new().with_annotations());
        assert!(plain.annotations.is_none());
        assert_eq!(plain.bits, named.bits);
        assert_eq!(plain.gates.len(), named.gates.len());
        assert_eq!(plain.derived.len(), named.derived.len());
        assert_eq!(plain.products, named.products);
        for inputs in [[true, true, false, true], [true, false, true, false]] {
            assert_eq!(plain.evaluate(&inputs), named.evaluate(&inputs));
        }

        let events = named.annotations.unwrap().events;
        assert_eq!(
            names(&events),
            [
                "inputs: 4",
                "enter and then xor",
                "left: 1, input",
                "sum: 1",
                "exit",
            ]
        );
        let Event::Exit { at } = &events[4] else {
            unreachable!()
        };
        assert_eq!((at.slots, at.gates, at.derived), (5, 1, 1));
        assert_eq!((at.additions, at.bindings), (0, 0));
    }

    #[test]
    fn an_empty_name_names_nothing() {
        let mut builder = BinaryCircuitBuilder::new().with_annotations();
        let input = builder.input().unwrap();
        builder.annotate_wires(|| "", &[input.clone()]);
        builder.annotate_input_wires(|| "", &[input.clone()]);
        builder.annotate_wires(|| "named", &[input]);
        let events = builder.build().annotations.unwrap().events;
        assert_eq!(names(&events), ["named: 1"]);
    }

    #[test]
    fn a_builder_that_records_nothing_evaluates_no_name() {
        let mut builder = BinaryCircuitBuilder::new();
        let input = builder.input().unwrap();
        builder.annotate_wires(|| -> String { panic!("evaluated") }, &[input.clone()]);
        builder.annotate_input_wires(|| -> String { panic!("evaluated") }, &[input]);
        builder.push_namespace(|| -> String { panic!("evaluated") });
        builder.pop_namespace();
        assert!(builder.build().annotations.is_none());
    }
}
