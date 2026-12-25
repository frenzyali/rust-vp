//! Makes an HEVC (H.265) key frame stand on its own.
//!
//! HEVC films usually have key frames that still name the pictures before them, because the frames
//! that follow need those. The key frame itself does not use them. But a decoder that starts there
//! makes an empty stand-in for each of them, and in a 4K film that is 25 megabytes apiece, up to
//! five times. For a seek-bar preview nothing follows, so [`stand_alone`] takes the names out.
//!
//! The list of names is in the header of each slice of the picture and has a length in bits, while
//! the picture data after the header must start at a full byte. So the list is replaced by an
//! empty one, and the bits then missing to a full byte are added as "extra header bits", which the
//! format has for later extensions and which decoders skip. The picture data is not touched.

use std::collections::BTreeMap;

// Kinds of units in the stream.
const FIRST_OPEN_KEY_FRAME: u8 = 16;
const LAST_OPEN_KEY_FRAME: u8 = 18;
const CLEAN_RANDOM_ACCESS: u8 = 21;
const FIRST_NOT_PICTURE: u8 = 32;
const SEQUENCE_PARAMETERS: u8 = 33;
const PICTURE_PARAMETERS: u8 = 34;

/// Every unit begins with two bytes that tell its kind.
const UNIT_HEADER: usize = 2;
/// The most extra header bits the format has room for.
const MOST_EXTRA_BITS: u32 = 7;

/// Takes the names of other pictures out of a key frame.
///
/// `description` is the decoder configuration from the film's header, `picture` the compressed key
/// frame. Returns both, changed, or `None` if there is nothing to take out or something is not as
/// expected: then the originals are to be used.
pub(crate) fn stand_alone(description: &[u8], picture: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let length_bytes = usize::from(description.get(21)? & 3) + 1;
    let described = units_of_description(description)?;
    let mut units = units_of_picture(picture, length_bytes)?;

    let mut sequences = BTreeMap::new();
    let mut pictures = BTreeMap::new();
    for unit in described.iter().map(|(_, unit)| *unit).chain(units.iter().map(Vec::as_slice)) {
        if in_enhancement_layer(unit)? {
            continue;
        }
        match kind(unit)? {
            SEQUENCE_PARAMETERS => {
                let (id, sequence) = Sequence::read(&unescaped(unit))?;
                sequences.insert(id, sequence);
            }
            PICTURE_PARAMETERS => {
                let (id, parameters) = Parameters::read(&unescaped(unit))?;
                pictures.insert(id, parameters);
            }
            _ => {}
        }
    }

    // The slices first: they decide how many extra header bits there have to be.
    let mut decided: Option<(u32, u32)> = None;
    for unit in &mut units {
        let kind = kind(unit)?;
        if kind >= FIRST_NOT_PICTURE || in_enhancement_layer(unit)? {
            continue;
        }
        if !(FIRST_OPEN_KEY_FRAME..=LAST_OPEN_KEY_FRAME).contains(&kind)
            && kind != CLEAN_RANDOM_ACCESS
        {
            return None;
        }
        let plain = unescaped(unit);
        let Some(names) = Names::find(&plain, &pictures, &sequences)? else {
            continue;
        };
        let choice = (names.parameters, names.extra_bits());
        if *decided.get_or_insert(choice) != choice {
            return None;
        }
        *unit = escaped(&names.taken_out(&plain));
    }
    let (changed, extra_bits) = decided?;

    // Then the parameters that announce those bits, wherever they are.
    let announce = |unit: &[u8]| -> Option<Vec<u8>> {
        let mut plain = unescaped(unit);
        let (id, parameters) = Parameters::read(&plain)?;
        if id == changed {
            let extra_bits = parameters.extra_bits + extra_bits;
            if extra_bits > MOST_EXTRA_BITS {
                return None;
            }
            for bit in 0..3 {
                set_bit(&mut plain, parameters.extra_bits_at + bit, extra_bits >> (2 - bit) & 1 == 1);
            }
        }
        Some(escaped(&plain))
    };
    let mut new_picture = Vec::with_capacity(picture.len() + 16);
    for unit in units {
        let unit = if kind(&unit)? == PICTURE_PARAMETERS && !in_enhancement_layer(&unit)? {
            announce(&unit)?
        } else {
            unit
        };
        let length = u32::try_from(unit.len()).ok()?.to_be_bytes();
        new_picture.extend_from_slice(length.get(4 - length_bytes..)?);
        new_picture.extend_from_slice(&unit);
    }
    let mut new_description = description.to_vec();
    for (at, unit) in described {
        if kind(unit)? == PICTURE_PARAMETERS && !in_enhancement_layer(unit)? {
            // Three bits change, not the length, so that nothing else has to move.
            let new = announce(unit)?;
            let place = new_description.get_mut(at..at + unit.len())?;
            if new.len() != place.len() {
                return None;
            }
            place.copy_from_slice(&new);
        }
    }
    Some((new_description, new_picture))
}

fn kind(unit: &[u8]) -> Option<u8> {
    Some(unit.first()? >> 1 & 0x3F)
}

/// Whether a unit belongs to an additional layer (3D, for example), which previews do not show.
fn in_enhancement_layer(unit: &[u8]) -> Option<bool> {
    Some(unit.first()? & 1 != 0 || unit.get(1)? >> 3 != 0)
}

/// The units in the decoder configuration, each with its position.
fn units_of_description(description: &[u8]) -> Option<Vec<(usize, &[u8])>> {
    let mut units = Vec::new();
    let mut at = 23;
    for _ in 0..*description.get(22)? {
        let count = two_bytes(description, at + 1)?;
        at += 3;
        for _ in 0..count {
            let len = two_bytes(description, at)?;
            at += 2;
            units.push((at, description.get(at..at + len)?));
            at += len;
        }
    }
    Some(units)
}

fn two_bytes(bytes: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_be_bytes([*bytes.get(at)?, *bytes.get(at + 1)?])))
}

/// The units of a picture, each of which has its length in front.
fn units_of_picture(mut picture: &[u8], length_bytes: usize) -> Option<Vec<Vec<u8>>> {
    let mut units = Vec::new();
    while !picture.is_empty() {
        let (length, rest) = picture.split_at_checked(length_bytes)?;
        let length = length.iter().fold(0, |sum, byte| (sum << 8) | usize::from(*byte));
        let (unit, rest) = rest.split_at_checked(length)?;
        units.push(unit.to_vec());
        picture = rest;
    }
    Some(units)
}

/// A unit without the bytes that keep its contents from looking like the start of another unit: a
/// 3 after two zeros.
fn unescaped(unit: &[u8]) -> Vec<u8> {
    let mut plain = Vec::with_capacity(unit.len());
    let mut zeros = 0;
    for &byte in unit {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        plain.push(byte);
    }
    plain
}

/// The opposite of [`unescaped`].
fn escaped(plain: &[u8]) -> Vec<u8> {
    let mut unit = Vec::with_capacity(plain.len() + plain.len() / 64 + 8);
    let mut zeros = 0;
    for &byte in plain {
        if zeros >= 2 && byte <= 3 {
            unit.push(3);
            zeros = 0;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        unit.push(byte);
    }
    if zeros >= 2 {
        unit.push(3);
    }
    unit
}

fn set_bit(bytes: &mut [u8], at: usize, on: bool) {
    if let Some(byte) = bytes.get_mut(at / 8) {
        let mask = 0x80 >> (at % 8);
        *byte = if on { *byte | mask } else { *byte & !mask };
    }
}

/// Reads a unit bit by bit.
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Bits<'a> {
    /// Starts after the two bytes that every unit begins with.
    fn of(unit: &'a [u8]) -> Self {
        Self {
            bytes: unit,
            at: UNIT_HEADER * 8,
        }
    }

    fn flag(&mut self) -> Option<bool> {
        let byte = *self.bytes.get(self.at / 8)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(bit == 1)
    }

    fn number(&mut self, bits: u32) -> Option<u32> {
        (0..bits).try_fold(0_u32, |sum, _| Some(sum << 1 | u32::from(self.flag()?)))
    }

    fn skip(&mut self, bits: usize) {
        self.at += bits;
    }

    /// A number of variable length: as many zeros as there are further bits after the first one.
    fn variable(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while !self.flag()? {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1 << zeros) - 1 + self.number(zeros)?)
    }
}

/// How many bits it takes to tell `count` things apart.
fn bits_for(count: u32) -> u32 {
    count.saturating_sub(1).checked_ilog2().map_or(0, |bits| bits + 1)
}

/// What the header of a slice depends on, from the sequence parameters.
struct Sequence {
    separate_colours: bool,
    /// How many bits a picture's number has.
    number_bits: u32,
    /// How many bits a slice's address has.
    address_bits: u32,
    /// How many pictures each of the prepared lists names.
    lists: Vec<u32>,
    /// How many long-term pictures are prepared, if the film uses such pictures at all.
    long_term: Option<u32>,
}

impl Sequence {
    fn read(unit: &[u8]) -> Option<(u32, Self)> {
        let mut bits = Bits::of(unit);
        bits.skip(4);
        let more_layers = bits.number(3)?;
        bits.skip(1);
        // Profile and level, for the film and then for each of its layers.
        bits.skip(88 + 8);
        let mut present = Vec::new();
        for _ in 0..more_layers {
            present.push((bits.flag()?, bits.flag()?));
        }
        if more_layers > 0 {
            bits.skip(2 * (8 - more_layers as usize));
        }
        for (profile, level) in present {
            bits.skip(if profile { 88 } else { 0 } + if level { 8 } else { 0 });
        }
        let id = bits.variable()?;
        let separate_colours = bits.variable()? == 3 && bits.flag()?;
        let (width, height) = (bits.variable()?, bits.variable()?);
        if bits.flag()? {
            // The part of the picture to show.
            for _ in 0..4 {
                bits.variable()?;
            }
        }
        // Bit depths.
        bits.variable()?;
        bits.variable()?;
        let number_bits = bits.variable()?.checked_add(4)?;
        let layers = if bits.flag()? { more_layers + 1 } else { 1 };
        for _ in 0..layers * 3 {
            bits.variable()?;
        }
        let block_bits = bits.variable()?.checked_add(bits.variable()?)?.checked_add(3)?;
        let block_size = 1_u32.checked_shl(block_bits)?;
        for _ in 0..4 {
            bits.variable()?;
        }
        if bits.flag()? && bits.flag()? {
            skip_scaling_lists(&mut bits)?;
        }
        bits.skip(2);
        if bits.flag()? {
            // Uncompressed blocks.
            bits.skip(8);
            bits.variable()?;
            bits.variable()?;
            bits.skip(1);
        }
        let mut lists = Vec::new();
        for _ in 0..bits.variable().filter(|count| *count <= 64)? {
            let list = list_length(&mut bits, &lists, false)?;
            lists.push(list);
        }
        let long_term = if bits.flag()? {
            Some(bits.variable()?)
        } else {
            None
        };
        if number_bits > 16 {
            return None;
        }
        let blocks = width.div_ceil(block_size).checked_mul(height.div_ceil(block_size))?;
        let sequence = Self {
            separate_colours,
            number_bits,
            address_bits: bits_for(blocks),
            lists,
            long_term,
        };
        Some((id, sequence))
    }
}

fn skip_scaling_lists(bits: &mut Bits) -> Option<()> {
    for size in 0..4 {
        for _ in 0..if size == 3 { 2 } else { 6 } {
            if bits.flag()? {
                let first = usize::from(size > 1);
                for _ in 0..first + 64.min(1 << (4 + 2 * size)) {
                    bits.variable()?;
                }
            } else {
                bits.variable()?;
            }
        }
    }
    Some(())
}

/// Reads a list of short-term pictures and returns how many it names. `prepared` are the lists
/// before it; `in_slice` tells whether it is in a slice's header or among the prepared ones.
fn list_length(bits: &mut Bits, prepared: &[u32], in_slice: bool) -> Option<u32> {
    if !prepared.is_empty() && bits.flag()? {
        // Described as a change of a prepared list.
        let back = if in_slice { bits.variable()? as usize + 1 } else { 1 };
        let changed = *prepared.get(prepared.len().checked_sub(back)?)?;
        bits.skip(1);
        bits.variable()?;
        let mut named = 0;
        for _ in 0..=changed {
            named += u32::from(bits.flag()? || bits.flag()?);
        }
        return Some(named);
    }
    let named = bits.variable()?.checked_add(bits.variable()?)?;
    if named > 32 {
        return None;
    }
    for _ in 0..named {
        bits.variable()?;
        bits.skip(1);
    }
    Some(named)
}

/// What the header of a slice depends on, from the picture parameters.
struct Parameters {
    sequence: u32,
    dependent_slices: bool,
    output_flag: bool,
    extra_bits: u32,
    /// Where the number of extra bits is written: three bits.
    extra_bits_at: usize,
}

impl Parameters {
    fn read(unit: &[u8]) -> Option<(u32, Self)> {
        let mut bits = Bits::of(unit);
        let id = bits.variable()?;
        let sequence = bits.variable()?;
        let dependent_slices = bits.flag()?;
        let output_flag = bits.flag()?;
        let extra_bits_at = bits.at;
        let parameters = Self {
            sequence,
            dependent_slices,
            output_flag,
            extra_bits: bits.number(3)?,
            extra_bits_at,
        };
        Some((id, parameters))
    }
}

/// Where a slice's header names other pictures. Positions are in bits.
struct Names {
    /// The picture parameters this slice uses.
    parameters: u32,
    /// Where the extra header bits belong.
    extra_at: usize,
    start: usize,
    end: usize,
    /// An empty list, as long as this film needs it.
    empty: &'static [bool],
}

impl Names {
    /// The inner `None` means that this slice names no pictures.
    fn find(
        unit: &[u8],
        pictures: &BTreeMap<u32, Parameters>,
        sequences: &BTreeMap<u32, Sequence>,
    ) -> Option<Option<Self>> {
        let mut bits = Bits::of(unit);
        let first = bits.flag()?;
        bits.skip(1);
        let id = bits.variable()?;
        let parameters = pictures.get(&id)?;
        let sequence = sequences.get(&parameters.sequence)?;
        if !first {
            let dependent = parameters.dependent_slices && bits.flag()?;
            bits.skip(sequence.address_bits as usize);
            if dependent {
                // It goes on with the header of the slice before it.
                return Some(None);
            }
        }
        let extra_at = bits.at;
        bits.skip(parameters.extra_bits as usize);
        // The kind of slice: a key frame has only the one that uses no other picture.
        if bits.variable()? != 2 {
            return None;
        }
        bits.skip(usize::from(parameters.output_flag));
        bits.skip(if sequence.separate_colours { 2 } else { 0 });
        bits.skip(sequence.number_bits as usize);

        let start = bits.at;
        if bits.flag()? {
            bits.skip(bits_for(sequence.lists.len() as u32) as usize);
        } else {
            list_length(&mut bits, &sequence.lists, true)?;
        }
        if let Some(prepared) = sequence.long_term {
            let from_prepared = if prepared > 0 { bits.variable()? } else { 0 };
            let count = from_prepared.checked_add(bits.variable()?)?;
            if count > 32 {
                return None;
            }
            for index in 0..count {
                if index < from_prepared {
                    bits.skip(bits_for(prepared) as usize);
                } else {
                    bits.skip(sequence.number_bits as usize + 1);
                }
                if bits.flag()? {
                    bits.variable()?;
                }
            }
        }
        let end = bits.at;

        // Not a prepared list; not a change of one; none before, none after; no long-term ones.
        let none = &[false, false, true, true, true, true];
        let from = usize::from(sequence.lists.is_empty());
        let to = match sequence.long_term {
            None => 4,
            Some(0) => 5,
            Some(_) => 6,
        };
        let empty = none.get(from..to)?;
        // Without prepared lists, the flag that is left out is the second one, not the first;
        // both are zero.
        if end - start <= empty.len() || end > unit.len() * 8 {
            return Some(None);
        }
        Some(Some(Self {
            parameters: id,
            extra_at,
            start,
            end,
            empty,
        }))
    }

    /// How many bits have to be added so that the data after the header starts at a full byte.
    fn extra_bits(&self) -> u32 {
        ((self.end - self.start - self.empty.len()) % 8) as u32
    }

    /// The slice with the empty list and the extra bits.
    fn taken_out(&self, unit: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(unit.len() + 1);
        let mut len = 0;
        let mut push = |bit: bool| {
            if len % 8 == 0 {
                out.push(0);
            }
            set_bit(&mut out, len, bit);
            len += 1;
        };
        let bit_at = |at: usize| unit.get(at / 8).is_some_and(|byte| byte >> (7 - at % 8) & 1 == 1);
        // Everything after the list keeps its place within a byte, so bits are only needed up to
        // the next full one.
        let full = self.end.next_multiple_of(8);
        (0..self.extra_at).for_each(|at| push(bit_at(at)));
        (0..self.extra_bits()).for_each(|_| push(false));
        (self.extra_at..self.start).for_each(|at| push(bit_at(at)));
        self.empty.iter().for_each(|bit| push(*bit));
        (self.end..full).for_each(|at| push(bit_at(at)));
        out.extend_from_slice(unit.get(full / 8..).unwrap_or_default());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes a unit bit by bit, the way the format describes it.
    struct Unit(Vec<bool>);

    impl Unit {
        fn new(kind: u8) -> Self {
            let mut unit = Self(Vec::new());
            unit.number(u32::from(kind) << 9 | 1, 16);
            unit
        }

        fn number(&mut self, value: u32, bits: u32) -> &mut Self {
            self.0.extend((0..bits).rev().map(|bit| bit < 32 && value >> bit & 1 == 1));
            self
        }

        fn variable(&mut self, values: &[u32]) -> &mut Self {
            for value in values {
                let bits = (value + 1).ilog2();
                self.number(0, bits).number(value + 1, bits + 1);
            }
            self
        }

        /// The unit, filled up to a full byte, followed by `data`.
        fn done(&mut self, data: &[u8]) -> Vec<u8> {
            self.number(1, 1);
            while !self.0.len().is_multiple_of(8) {
                self.0.push(false);
            }
            let byte = |bits: &[bool]| bits.iter().fold(0, |sum, bit| sum << 1 | u8::from(*bit));
            let plain: Vec<u8> = self.0.chunks(8).map(byte).chain(data.iter().copied()).collect();
            escaped(&plain)
        }
    }

    /// Sequence parameters for a 4K film: 60 x 34 blocks, so 11 bits for a slice's address.
    fn sequence(lists: bool, long_term: bool) -> Vec<u8> {
        let mut unit = Unit::new(SEQUENCE_PARAMETERS);
        unit.number(0, 4).number(1, 3).number(1, 1).number(0, 96);
        // One more layer, with a level of its own.
        unit.number(0b01, 2).number(0, 14).number(0, 8);
        unit.variable(&[0, 1, 3840, 2160]).number(1, 1).variable(&[0, 0, 0, 4]);
        unit.variable(&[2, 2, 4]).number(1, 1).variable(&[4, 2, 0, 5, 2, 0]);
        unit.variable(&[0, 3, 0, 3, 0, 0]).number(0, 1).number(0b11, 2).number(0, 1);
        if lists {
            // Two pictures before, none after; then the same list, changed.
            unit.variable(&[2, 2, 0, 0]).number(1, 1).variable(&[3]).number(1, 1);
            unit.number(1, 1).number(0, 1).variable(&[0]).number(0b111, 3);
        } else {
            unit.variable(&[0]);
        }
        if long_term {
            unit.number(1, 1).variable(&[2]).number(7, 8).number(1, 1).number(9, 8).number(1, 1);
        } else {
            unit.number(0, 1);
        }
        unit.number(0b100, 3).done(&[])
    }

    fn parameters() -> Vec<u8> {
        Unit::new(PICTURE_PARAMETERS).variable(&[0, 0]).number(0b10_0000, 6).done(&[1, 2, 3])
    }

    /// A slice of a key frame that names pictures with `names`.
    fn slice(kind: u8, first: bool, names: &dyn Fn(&mut Unit)) -> Vec<u8> {
        let mut unit = Unit::new(kind);
        unit.number(u32::from(first), 1).number(0, 1).variable(&[0]);
        if !first {
            unit.number(0, 1).number(1000, 11);
        }
        unit.variable(&[2]).number(200, 8);
        names(&mut unit);
        // What follows in the header, then the picture data.
        unit.number(0b1_0110, 5).done(DATA)
    }

    const DATA: &[u8] = &[0, 0, 0, 0, 0, 1, 0xAB, 0, 0, 3, 0xCD, 0, 0];

    fn description(units: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![0; 21];
        out.extend([3, units.len() as u8]);
        for unit in units {
            out.extend([unit[0] >> 1, 0, 1]);
            out.extend((unit.len() as u16).to_be_bytes());
            out.extend(unit);
        }
        out
    }

    fn picture(units: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        for unit in units {
            out.extend((unit.len() as u32).to_be_bytes());
            out.extend(unit);
        }
        out
    }

    /// Checks that the slices name nothing any more, and that everything else is as it was.
    fn check(sequence: Vec<u8>, names: &dyn Fn(&mut Unit)) {
        let before = [
            parameters(),
            slice(CLEAN_RANDOM_ACCESS, true, names),
            slice(CLEAN_RANDOM_ACCESS, false, names),
        ];
        let described = description(&[sequence.clone(), parameters()]);
        let (new_description, new_picture) = stand_alone(&described, &picture(&before)).unwrap();
        let units = units_of_picture(&new_picture, 4).unwrap();
        assert_eq!(units.len(), before.len());

        let (id, sequence) = Sequence::read(&unescaped(&sequence)).unwrap();
        let sequences = BTreeMap::from([(id, sequence)]);
        let (id, announced) = Parameters::read(&unescaped(&units[0])).unwrap();
        let inside = units_of_description(&new_description).unwrap();
        assert_eq!(inside[1].1, units[0], "the same in both places");
        assert_eq!(new_description.len(), described.len());
        let pictures = BTreeMap::from([(id, announced)]);

        for (new, old) in units.iter().zip(&before).skip(1) {
            let plain = unescaped(new);
            assert!(Names::find(&plain, &pictures, &sequences).unwrap().is_none(), "names are gone");
            // The rest of the header and the data end the same way, at a full byte.
            let old = unescaped(old);
            assert!(plain.ends_with(DATA) && old.ends_with(DATA));
            let last = |unit: &[u8]| {
                let head = &unit[..unit.len() - DATA.len()];
                let bits: Vec<bool> = (0..head.len() * 8)
                    .map(|at| head[at / 8] >> (7 - at % 8) & 1 == 1)
                    .collect();
                let end = bits.iter().rposition(|bit| *bit).unwrap();
                bits[end - 5..end].to_vec()
            };
            assert_eq!(last(&plain), last(&old));
        }
    }

    #[test]
    fn names_of_other_pictures_are_taken_out() {
        // A list of its own: three pictures before this one.
        let own = |unit: &mut Unit| {
            unit.number(0, 1);
            unit.variable(&[3, 0, 0]).number(1, 1).variable(&[7]).number(0, 1).variable(&[100]);
            unit.number(1, 1);
        };
        check(sequence(false, false), &own);
        // The same where there are prepared lists, so that one more flag comes first.
        check(sequence(true, false), &|unit| {
            unit.number(0b00, 2).variable(&[1, 1, 5]).number(1, 1).variable(&[900]).number(1, 1);
        });
        // A change of the prepared list before the last, which names two.
        check(sequence(true, false), &|unit| {
            unit.number(0b01, 2).variable(&[1]).number(1, 1).variable(&[30]).number(0b1001, 4);
        });
        // Long-term pictures as well: one prepared, one described here.
        check(sequence(true, true), &|unit| {
            unit.number(0b11, 2).variable(&[1, 1]).number(1, 1).number(0, 1);
            unit.number(33, 8).number(1, 1).number(1, 1).variable(&[2]);
        });
        // More bits of every remainder, so that every number of extra bits is needed once.
        for distance in [0, 1, 3, 7, 15, 31, 63, 127, 255, 511, 1023] {
            for used in 0..2 {
                check(sequence(false, false), &|unit| {
                    unit.number(0, 1).variable(&[1, 0, distance]).number(used, 1);
                });
            }
        }
    }

    #[test]
    fn pictures_that_name_none_are_left_alone() {
        let described = description(&[sequence(false, false), parameters()]);
        let none = |unit: &mut Unit| {
            unit.number(0, 1).variable(&[0, 0]);
        };
        let named = |unit: &mut Unit| {
            unit.number(0, 1).variable(&[1, 0, 0]).number(1, 1);
        };
        let nameless = picture(&[slice(CLEAN_RANDOM_ACCESS, true, &none)]);
        assert_eq!(stand_alone(&described, &nameless), None);
        // Kind 19 is a key frame that never names any, kind 1 not a key frame.
        for kind in [19, 1] {
            assert_eq!(stand_alone(&described, &picture(&[slice(kind, true, &named)])), None);
        }
        // Slices that do not agree.
        let mixed = [
            slice(CLEAN_RANDOM_ACCESS, true, &named),
            slice(CLEAN_RANDOM_ACCESS, false, &|unit| {
                unit.number(0, 1).variable(&[1, 0, 1]).number(1, 1);
            }),
        ];
        assert_eq!(stand_alone(&described, &picture(&mixed)), None);
    }

    #[test]
    fn damaged_pictures_do_no_harm() {
        let named = |unit: &mut Unit| {
            unit.number(0b01, 2).variable(&[1]).number(1, 1).variable(&[30]).number(0b1001, 4);
        };
        let described = description(&[sequence(true, true), parameters()]);
        let whole = picture(&[parameters(), slice(CLEAN_RANDOM_ACCESS, true, &named)]);
        for len in 0..described.len() {
            stand_alone(&described[..len], &whole);
        }
        for len in 0..whole.len() {
            stand_alone(&described, &whole[..len]);
        }
        for at in 0..described.len() + whole.len() {
            for bit in 0..8 {
                let (mut described, mut whole) = (described.clone(), whole.clone());
                match at.checked_sub(described.len()) {
                    None => described[at] ^= 1 << bit,
                    Some(at) => whole[at] ^= 1 << bit,
                }
                stand_alone(&described, &whole);
            }
        }
    }

    #[test]
    fn escaping_can_be_undone() {
        for plain in [
            &[1, 2, 0, 0, 0, 0, 0, 1, 0, 0, 2, 0, 0, 3, 0, 0, 4][..],
            &[0, 0],
            &[0, 0, 3],
            &[9, 0],
            &[],
        ] {
            let unit = escaped(plain);
            assert_eq!(unescaped(&unit), plain);
            assert!(!unit.windows(3).any(|three| matches!(three, [0, 0, 0..=2])), "{unit:?}");
        }
        assert_eq!(escaped(&[5, 0, 0, 1]), [5, 0, 0, 3, 1]);
    }

    #[test]
    fn things_are_told_apart_with_as_few_bits_as_possible() {
        for (count, bits) in [(0, 0), (1, 0), (2, 1), (3, 2), (4, 2), (5, 3), (2040, 11)] {
            assert_eq!(bits_for(count), bits, "{count}");
        }
    }
}
