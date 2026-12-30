// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Markup the code writes: a string, a template, or those joined with `+`,
//! read as one, with each value it holds in its place.
//!
//! What a condition gives one of is read in the condition's place, and the
//! markup once for each side, as each may be there: what one side starts, as a
//! tag or the name of an attribute, another does not go on with.
//!
//! What a reader sees of it is told by where it is in the source. A text is
//! all of what is read together: what is between two tags, but for those of
//! inline elements, which are a part of the text around them, as a link in a
//! sentence is. Inline elements with no text around them, as the links of a
//! menu, hold a text each. A value in a text is a part of it, as a count is.
//! So are the words a condition gives one of where a text, or another value,
//! is beside them; by themselves, each is a text of its own.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use intlify_authoring::{ByteRange, InputSegment};
use oxc_ast::ast::{
    BinaryOperator, Expression, LogicalOperator, StringLiteral, TemplateElement, TemplateLiteral,
};
use oxc_span::{GetSpan, Span};

use super::{decoded, read, space_before, start_tag, At, Markup, Piece, VALUE};
use crate::cooked::{cook_string, cook_template, CookFailure, Cooked};
use crate::limits::JsAuthoringLimits;
use crate::syntax::{element_has_letter, has_letter, is_blank, is_blank_character, transparent};

/// The names of the elements of HTML, those it had among them, of SVG and of
/// `MathML`, in lower case.
const ELEMENTS: &str = "\
    a abbr acronym address animate animatemotion animatetransform annotation applet area article \
    aside audio b base basefont bdi bdo bgsound big blink blockquote body br button canvas \
    caption center circle cite clippath code col colgroup data datalist dd defs del desc details \
    dfn dialog dir discard div dl dt ellipse em embed feblend fecolormatrix fecomponenttransfer \
    fecomposite feconvolvematrix fediffuselighting fedisplacementmap fedistantlight fedropshadow \
    feflood fefunca fefuncb fefuncg fefuncr fegaussianblur feimage femerge femergenode \
    femorphology feoffset fepointlight fespecularlighting fespotlight fetile feturbulence \
    fieldset figcaption figure filter font footer foreignobject form frame frameset g h1 h2 h3 \
    h4 h5 h6 head header hgroup hr html i iframe image img input ins kbd keygen label legend li \
    line lineargradient link listing main map mark marker marquee mask math menu menuitem merror \
    meta metadata meter mfrac mi mmultiscripts mn mo mover mpadded mpath mphantom mprescripts \
    mroot mrow ms mspace msqrt mstyle msub msubsup msup mtable mtd mtext mtr munder munderover \
    nav nobr noembed noframes noscript object ol optgroup option output p param path pattern \
    picture plaintext polygon polyline pre progress q radialgradient rb rect rp rt rtc ruby s \
    samp script search section select selectedcontent semantics set slot small source span stop \
    strike strong style sub summary sup svg switch symbol table tbody td template text textarea \
    textpath tfoot th thead time title tr track tspan tt u ul use var video view wbr xmp";

/// The elements whose start tag, with no attribute but what a value gives, says
/// that what it starts is markup. The name of any other, such as `path` or
/// `title`, may as well stand for what is to be written there, as in `<path>`,
/// and so may what has more in it, as `<a valid name>`.
const PLAIN: &str = "\
    a b blockquote body br button canvas dd div dl dt em g h1 h2 h3 h4 h5 h6 head hr html i \
    iframe img kbd li mark nav ol optgroup option p pre s span strong sub sup svg table tbody td \
    textarea tfoot th thead tr u ul wbr";

/// The most versions of markup that are read. Where it has more, each that is
/// read has the sides of more than one, a side after another.
const MOST_VERSIONS: usize = 64;

/// The most bytes that are read of the versions of markup, but for the first:
/// fewer of them are read of a long one.
const MOST_READ: usize = 1 << 22;

/// What an expression is read with.
pub(crate) struct Reading<'r> {
    /// The text of the source it is in.
    pub(crate) source: &'r str,
    pub(crate) limits: &'r JsAuthoringLimits,
    /// Whether an expression is the global `String.raw`, whose value is the
    /// template it tags.
    pub(crate) is_raw: &'r dyn Fn(&Expression<'_>) -> bool,
}

/// Markup an expression writes.
pub(crate) struct WrittenMarkup<'x, 'a> {
    /// All of it, with [`VALUE`] in the place of each value, and each side of
    /// a condition after the one before it.
    markup: String,
    /// What it is made of, in order, with nothing between two of them.
    parts: Vec<Part<'x, 'a>>,
    /// The places it is written in, each after the one it is in. The first is
    /// all of the expression.
    places: Vec<Place>,
    conditions: Vec<&'x Expression<'a>>,
    /// Each string and each template in it that holds a letter, with its
    /// place, in order.
    strings: Vec<(usize, Spelling<'x, 'a>)>,
    /// How many values it has.
    values: usize,
}

/// A string or a template in the source.
#[derive(Clone, Copy)]
pub(crate) enum Spelling<'x, 'a> {
    String(&'x StringLiteral<'a>),
    /// A template, and whether its text is as it is spelled.
    Template(&'x TemplateLiteral<'a>, bool),
}

/// What markup is made of.
struct Part<'x, 'a> {
    /// Where it is in the markup.
    at: Range<usize>,
    /// Where it is in the source: what a string or a template spells, or a
    /// value, with the `${` and `}` around it in a template.
    span: Span,
    /// The innermost place it is in.
    place: usize,
    is: Is<'x, 'a>,
}

enum Is<'x, 'a> {
    /// What the source spells, with where each run of it is there; none where
    /// that is not known.
    Spelled(Vec<InputSegment>),
    /// A value, with its place among those of the markup.
    Value(&'x Expression<'a>, usize),
}

/// A place in the source that markup is written in.
struct Place {
    /// Which of the parts it holds.
    parts: Range<usize>,
    span: Span,
    /// The one it is in; the first is in none, and names itself.
    around: usize,
    /// The innermost side of a condition it is in, or is; the first place for
    /// none.
    side: usize,
    holds: Holds,
    /// Which versions of the markup it is in.
    versions: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
    /// What a string, a template, or a sum of them writes: what is in it is
    /// where the source has it.
    Written,
    /// What a `${…}` of a template gives, or a condition, which is seen where
    /// that is.
    Value,
    /// What one side of a condition gives, the condition being this one of
    /// those in the markup.
    Side(usize),
}

/// What is written where each condition gives one of its sides.
#[derive(Default)]
struct Version {
    text: String,
    /// The parts it has, in order: where each is in it, and which it is.
    parts: Vec<(Range<usize>, usize)>,
    /// Where each place is in it. One it does not have holds nothing.
    places: Vec<Range<usize>>,
}

/// What a reader sees of markup the code writes.
#[derive(Default)]
pub(crate) struct Seen<'x, 'a> {
    /// Where each text is, in source order.
    pub(crate) texts: Vec<Span>,
    /// Where each text is that an element marked `translate="no"` keeps, in
    /// source order.
    pub(crate) kept: Vec<Span>,
    /// Each value that is no part of a text, and that is not settled, in
    /// source order.
    pub(crate) values: Vec<&'x Expression<'a>>,
    /// Each string and each template that holds a letter and is all in an
    /// attribute of which nothing says whether a reader is told it, in source
    /// order.
    pub(crate) strings: Vec<Spelling<'x, 'a>>,
    /// Which of the values of the markup a reader may see, but for those an
    /// element keeps: each by its place among them.
    shown: BTreeSet<usize>,
    /// Which of them are in such an attribute.
    untold: BTreeSet<usize>,
}

/// Whether an element has the name `name`: HTML, SVG or `MathML` has one, it is
/// one a page may define, or a value gives it.
fn is_element(name: &str) -> bool {
    if name.starts_with(VALUE) || is_heading_of_a_value(name) {
        return true;
    }
    // `<Image missing>` is no tag, as it starts with a capital and goes on in
    // small letters.
    if name.starts_with(|first: char| first.is_ascii_uppercase())
        && name.contains(|ch: char| ch.is_ascii_lowercase())
    {
        return false;
    }
    let name = name.to_ascii_lowercase();
    is_one_of(ELEMENTS, &name)
        || (name.contains('-')
            && name.starts_with(|first: char| first.is_ascii_lowercase())
            && name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '.' | '_')))
}

/// Whether `name` is one of `names`, which has a space between two of them.
fn is_one_of(names: &str, name: &str) -> bool {
    names.split(' ').any(|one| one == name)
}

/// Whether `name` is that of a heading, the level of which a value gives.
fn is_heading_of_a_value(name: &str) -> bool {
    name.strip_suffix(VALUE)
        .is_some_and(|name| name.eq_ignore_ascii_case("h"))
}

/// Whether a `<` that a value comes after starts a tag, where `before` is what
/// comes before it and `after` what comes after the name: the tag ends, and
/// what is in it reads as attributes. Another says that something is less, as
/// in `<${least} min (n=${count})` and `size<${most} AND kind='a'`.
fn starts_a_tag(before: &str, after: &str) -> bool {
    let is_name = |name: &str| {
        name.chars().all(|ch| {
            ch.is_ascii_alphanumeric() || matches!(ch, VALUE | ':' | '@' | '.' | '?' | '_' | '-')
        })
    };
    let is_compared = |last: char| last.is_alphanumeric() || matches!(last, ')' | ']');
    let end = after.find(['<', '>']);
    !before.ends_with(is_compared)
        && end.is_some_and(|end| {
            let tag = start_tag(&after[..end], 0);
            after[end..].starts_with('>') && tag.attributes.iter().all(|it| is_name(&it.name))
        })
}

/// Whether `text`, what is before the first tag, starts an address that holds
/// markup, as `data:image/svg+xml,<svg …>` does.
fn starts_an_address(text: &str) -> bool {
    ["data:application/", "data:image/", "data:text/"]
        .iter()
        .any(|start| text.contains(start))
}

/// What a text may be made of.
struct Atom {
    /// Where it is in the version of the markup.
    at: Range<usize>,
    /// The part of the markup it is, or is in.
    part: usize,
    /// The innermost side of a condition it is in; the first place for none.
    side: usize,
    /// The element whose text it is.
    element: usize,
    is: AtomIs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AtomIs {
    /// It holds a letter.
    Text,
    /// It holds none, as `×`, or its element keeps it.
    Mark,
    /// A value nothing says is localized, or is no text.
    Loose,
    /// A value of which something does.
    Settled,
}

/// What `sum` joins with `+`, in order. All that comes before the first string
/// is one of them, as numbers may be added there.
fn joined<'x, 'a>(
    sum: &'x Expression<'a>,
    reading: &Reading<'_>,
) -> impl Iterator<Item = &'x Expression<'a>> {
    let mut first = sum;
    // Each sum, and what it adds to the one in it, from the outermost.
    let mut sums = Vec::new();
    while let Expression::BinaryExpression(sum) = transparent(first) {
        if sum.operator != BinaryOperator::Addition {
            break;
        }
        sums.push((first, &sum.right));
        first = &sum.left;
    }
    if !reading.spells(first) {
        while let Some((sum, _)) = sums.pop_if(|(_, right)| !reading.spells(right)) {
            first = sum;
        }
    }
    let added = sums.into_iter().rev().map(|(_, right)| right);
    std::iter::once(first).chain(added)
}

impl Reading<'_> {
    /// Whether `expression` writes a string: it is one, a template, a sum one
    /// of whose operands does, or a condition one of whose sides does.
    fn spells(&self, expression: &Expression<'_>) -> bool {
        self.spells_any(expression, &mut |_| true)
    }

    /// Whether a part of a string or a template that `expression` writes is
    /// `one`.
    pub(crate) fn spells_any(
        &self,
        expression: &Expression<'_>,
        one: &mut dyn FnMut(&str) -> bool,
    ) -> bool {
        // A sum of many, and a condition with many sides, are long and not
        // deep, and are walked as they are.
        let mut left = vec![expression];
        while let Some(expression) = left.pop() {
            match transparent(expression) {
                Expression::StringLiteral(literal) => {
                    if one(&literal.value) {
                        return true;
                    }
                }
                Expression::TemplateLiteral(template) => {
                    if self.template_spells(template, false, one) {
                        return true;
                    }
                }
                Expression::TaggedTemplateExpression(tagged) if (self.is_raw)(&tagged.tag) => {
                    if self.template_spells(&tagged.quasi, true, one) {
                        return true;
                    }
                }
                Expression::BinaryExpression(sum) if sum.operator == BinaryOperator::Addition => {
                    left.extend([&sum.right, &sum.left]);
                }
                Expression::ConditionalExpression(either) => {
                    left.extend([&either.alternate, &either.consequent]);
                }
                Expression::LogicalExpression(either) => {
                    left.push(&either.right);
                    if either.operator != LogicalOperator::And {
                        left.push(&either.left);
                    }
                }
                _ => {}
            }
        }
        false
    }

    /// As [`Self::spells_any`], for the template of a tag, or one that writes
    /// what is spelled as it is, where `raw`.
    pub(crate) fn template_spells(
        &self,
        template: &TemplateLiteral<'_>,
        raw: bool,
        one: &mut dyn FnMut(&str) -> bool,
    ) -> bool {
        template.quasis.iter().any(|part| one(spelled(part, raw)))
            || template
                .expressions
                .iter()
                .any(|value| self.spells_any(value, one))
    }

    /// What `part` of a template is written as, with where that is in the
    /// source, unless they differ, as a line that ends another way there does.
    fn as_written(&self, part: &TemplateElement<'_>) -> Result<Cooked, CookFailure> {
        let raw = part.value.raw.as_str();
        let range = part.span.start as usize..part.span.end as usize;
        if self.source.get(range) != Some(raw) {
            return Err(CookFailure::Disagreement);
        }
        let range = |from: u32, to: u32| {
            ByteRange::new(from.into(), to.into()).map_err(|_| CookFailure::Disagreement)
        };
        let all = range(0, part.span.size())?;
        let run = InputSegment::new(all, range(part.span.start, part.span.end)?);
        Ok(Cooked {
            text: raw.to_owned(),
            input_map: vec![run],
        })
    }
}

/// The text `cooked` holds, with where each run of it is in the source, or
/// what `otherwise` gives when it could not be read.
fn text_and_runs<'t>(
    cooked: Result<Cooked, CookFailure>,
    otherwise: impl FnOnce() -> Cow<'t, str>,
) -> (String, Vec<InputSegment>) {
    cooked.map_or_else(
        |_| (otherwise().into_owned(), Vec::new()),
        |cooked| (cooked.text, cooked.input_map),
    )
}

/// What `part` of a template spells: its text, or as it is written where
/// `raw`, or where it is no text.
fn spelled<'x>(part: &'x TemplateElement<'_>, raw: bool) -> &'x str {
    match &part.value.cooked {
        Some(cooked) if !raw => cooked,
        _ => &part.value.raw,
    }
}

/// `text`, the value of a literal the parser read, with U+FFFD in the place of
/// each lone surrogate, after which the parser writes its number.
fn without_surrogates(text: &str, lone_surrogates: bool) -> Cow<'_, str> {
    if !lone_surrogates {
        return text.into();
    }
    let mut parts = text.split(char::REPLACEMENT_CHARACTER);
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        out.push(char::REPLACEMENT_CHARACTER);
        out.push_str(part.get(4..).unwrap_or_default());
    }
    out.into()
}

/// What is made of a template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Made {
    /// The string it writes.
    String,
    /// The string it writes, its text as it is spelled.
    Raw,
    /// What a tag makes of it.
    Tagged,
}

/// Where what a template has written so far ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ends {
    /// In no tag.
    Outside,
    /// In a tag, and in no value of it.
    Tag,
    /// After the `=` of an attribute, where the value starts.
    Value,
    /// In a value without quotes.
    Bare,
    /// In a value that this quote ends.
    Quoted(char),
}

impl Ends {
    /// Where `text` ends, which comes after what ends here.
    fn after(self, text: &str) -> Self {
        text.chars().fold(self, |ends, ch| match ends {
            Self::Outside if ch == '<' => Self::Tag,
            Self::Quoted(quote) if ch == quote => Self::Tag,
            Self::Outside | Self::Quoted(_) => ends,
            _ if ch == '>' => Self::Outside,
            Self::Tag if ch == '=' => Self::Value,
            Self::Value if matches!(ch, '"' | '\'') => Self::Quoted(ch),
            Self::Value if !ch.is_ascii_whitespace() => Self::Bare,
            Self::Bare if ch.is_ascii_whitespace() => Self::Tag,
            _ => ends,
        })
    }

    /// Where the value of a `${…}` ends, which comes after what ends here.
    fn after_a_value(self) -> Self {
        if self == Self::Value {
            Self::Bare
        } else {
            self
        }
    }
}

/// Whether a value without quotes ends before `text`.
fn ends_a_value(text: &str) -> bool {
    text.starts_with("/>")
        || text.starts_with(|first: char| first.is_ascii_whitespace() || first == '>')
}

/// Reads the markup an expression writes.
struct Writer<'r, 'x, 'a> {
    reading: &'r Reading<'r>,
    written: WrittenMarkup<'x, 'a>,
    /// The innermost place being read.
    place: usize,
    /// How many conditions were read.
    chosen: usize,
}

impl<'x, 'a> Writer<'_, 'x, 'a> {
    /// Read `inside` as what the place at `span` holds.
    fn within(&mut self, span: Span, holds: Holds, inside: impl FnOnce(&mut Self)) {
        let around = self.place;
        let from = self.written.parts.len();
        self.place = self.written.places.len();
        let side = match holds {
            Holds::Side(_) => self.place,
            Holds::Written | Holds::Value => self
                .written
                .places
                .get(around)
                .map_or(0, |place| place.side),
        };
        self.written.places.push(Place {
            parts: from..from,
            span,
            around,
            side,
            holds,
            versions: 0..1,
        });
        inside(self);
        let to = self.written.parts.len();
        self.written.places[self.place].parts.end = to;
        self.place = around;
    }

    /// Add a part, which writes `text`.
    fn part(&mut self, text: &str, span: Span, is: Is<'x, 'a>) {
        if text.is_empty() {
            return;
        }
        let from = self.written.markup.len();
        self.written.markup.push_str(text);
        self.written.parts.push(Part {
            at: from..self.written.markup.len(),
            span,
            place: self.place,
            is,
        });
    }

    /// Add `expression`, which is at `span`, as a value.
    fn value(&mut self, expression: &'x Expression<'a>, span: Span) {
        let mut value = [0; 4];
        let is = Is::Value(expression, self.written.values);
        self.written.values += 1;
        self.part(VALUE.encode_utf8(&mut value), span, is);
    }

    /// Add what `expression` writes, or it as a value, which is at `hole`
    /// where a template holds it.
    fn add(&mut self, expression: &'x Expression<'a>, hole: Option<Span>) {
        match hole {
            _ if !self.reading.spells(expression) => {
                self.value(expression, hole.unwrap_or_else(|| expression.span()));
            }
            Some(span) => {
                self.within(span, Holds::Value, |writer| writer.spell(expression));
            }
            None => self.spell(expression),
        }
    }

    /// Add what `expression`, which writes a string, does.
    fn spell(&mut self, expression: &'x Expression<'a>) {
        match transparent(expression) {
            Expression::StringLiteral(literal) => self.string(literal),
            Expression::TemplateLiteral(template) => {
                self.template(template, template.span, Made::String);
            }
            Expression::TaggedTemplateExpression(tagged) => {
                self.template(&tagged.quasi, tagged.span, Made::Raw);
            }
            sum @ Expression::BinaryExpression(_) => {
                self.within(sum.span(), Holds::Written, |writer| {
                    for operand in joined(sum, writer.reading) {
                        writer.add(operand, None);
                    }
                });
            }
            condition => {
                let span = expression.span();
                let chosen = Holds::Side(self.chosen);
                self.chosen += 1;
                self.within(span, Holds::Value, |writer| {
                    for side in writer.sides(condition) {
                        writer.within(span, chosen, |writer| {
                            if let Some(side) = side {
                                writer.add(side, None);
                            }
                        });
                    }
                });
            }
        }
    }

    /// What `expression`, a condition, gives one of, in order, with nothing
    /// for what `&&` gives where it does not give its right side; and note
    /// what chooses it.
    fn sides(&mut self, expression: &'x Expression<'a>) -> Vec<Option<&'x Expression<'a>>> {
        let mut sides = Vec::new();
        let mut left = vec![Some(expression)];
        while let Some(expression) = left.pop() {
            match expression.map(transparent) {
                Some(Expression::ConditionalExpression(either)) => {
                    self.written.conditions.push(&either.test);
                    left.extend([Some(&either.alternate), Some(&either.consequent)]);
                }
                Some(Expression::LogicalExpression(either)) => {
                    if either.operator == LogicalOperator::And {
                        self.written.conditions.push(&either.left);
                        left.extend([None, Some(&either.right)]);
                    } else {
                        left.extend([Some(&either.right), Some(&either.left)]);
                    }
                }
                _ => sides.push(expression),
            }
        }
        sides
    }

    fn string(&mut self, literal: &'x StringLiteral<'a>) {
        if has_letter(&literal.value, literal.lone_surrogates) {
            let place = self.written.places.len();
            let spelling = Spelling::String(literal);
            self.written.strings.push((place, spelling));
        }
        let cooked = cook_string(self.reading.source, literal, self.reading.limits);
        let (text, runs) = text_and_runs(cooked, || {
            without_surrogates(&literal.value, literal.lone_surrogates)
        });
        self.within(literal.span, Holds::Written, |writer| {
            writer.part(&text, literal.span, Is::Spelled(runs));
        });
    }

    /// Add what `template`, which is at `span` with its tag, writes, of which
    /// `made` is made.
    fn template(&mut self, template: &'x TemplateLiteral<'a>, span: Span, made: Made) {
        let raw = made == Made::Raw;
        if template.quasis.iter().any(element_has_letter) {
            let place = self.written.places.len();
            let spelling = Spelling::Template(template, raw);
            self.written.strings.push((place, spelling));
        }
        self.within(span, Holds::Written, |writer| {
            let mut ends = Ends::Outside;
            for (index, part) in template.quasis.iter().enumerate() {
                let cooked = if raw {
                    writer.reading.as_written(part)
                } else {
                    cook_template(writer.reading.source, part, writer.reading.limits)
                };
                let (text, runs) = text_and_runs(cooked, || {
                    without_surrogates(spelled(part, raw), part.lone_surrogates && !raw)
                });
                writer.part(&text, part.span, Is::Spelled(runs));
                ends = ends.after(&text);
                if let Some(value) = template.expressions.get(index) {
                    // The parts of a template are all of it but the `${`, the
                    // value, and the `}`.
                    let next = template.quasis.get(index + 1);
                    let to = next.map_or(template.span.end, |next| next.span.start);
                    let hole = Span::new(part.span.end, to);
                    // A tag gives an attribute the value itself, as in
                    // `<my-tip .text=${…}>`, whatever is written in it.
                    let is_whole = next.is_some_and(|next| ends_a_value(spelled(next, raw)));
                    if made == Made::Tagged && ends == Ends::Value && is_whole {
                        writer.value(value, hole);
                    } else {
                        writer.add(value, Some(hole));
                    }
                    ends = ends.after_a_value();
                }
            }
        });
    }
}

impl<'x, 'a> WrittenMarkup<'x, 'a> {
    /// What `expression` writes; nothing where it writes no string, as a call
    /// or a name does not.
    pub(crate) fn of(expression: &'x Expression<'a>, reading: &Reading<'_>) -> Option<Self> {
        reading.spells(expression).then(|| {
            Self::read(reading, |writer| {
                writer.within(expression.span(), Holds::Written, |writer| {
                    writer.add(expression, None);
                });
            })
        })
    }

    /// What `template`, which a tag is given, writes.
    pub(crate) fn of_template(template: &'x TemplateLiteral<'a>, reading: &Reading<'_>) -> Self {
        Self::read(reading, |writer| {
            writer.template(template, template.span, Made::Tagged);
        })
    }

    fn read(reading: &Reading<'_>, read: impl FnOnce(&mut Writer<'_, 'x, 'a>)) -> Self {
        let mut writer = Writer {
            reading,
            written: Self {
                markup: String::new(),
                parts: Vec::new(),
                places: Vec::new(),
                conditions: Vec::new(),
                strings: Vec::new(),
                values: 0,
            },
            place: 0,
            chosen: 0,
        };
        read(&mut writer);
        let Writer {
            mut written,
            chosen,
            ..
        } = writer;
        written.number_versions(chosen);
        written
    }

    /// Say which versions each place is in, where there are `conditions` of
    /// them: each side of one is in a version that no other side of it is, and
    /// the versions go through the sides of two conditions side by side.
    fn number_versions(&mut self, conditions: usize) {
        // How many versions what is in each place takes, and in the sides of
        // each condition. A place comes after the one it is in.
        let mut takes = vec![1; self.places.len()];
        let mut sides_take = vec![0; conditions];
        for (index, place) in self.places.iter().enumerate().rev() {
            let inside = if let Holds::Side(condition) = place.holds {
                sides_take[condition] += takes[index];
                sides_take[condition]
            } else {
                takes[index]
            };
            takes[place.around] = takes[place.around].max(inside);
        }
        // Those the sides of each condition that come next are in.
        let mut left: Vec<Option<Range<usize>>> = vec![None; conditions];
        for index in 0..self.places.len() {
            let mut versions = if index == 0 {
                0..takes[0]
            } else {
                self.places[self.places[index].around].versions.clone()
            };
            if let Holds::Side(condition) = self.places[index].holds {
                let left = left[condition].get_or_insert(versions);
                sides_take[condition] -= takes[index];
                // The last has all that are left.
                let end = if sides_take[condition] == 0 {
                    left.end
                } else {
                    left.start + takes[index]
                };
                versions = left.start..end;
                left.start = end;
            }
            self.places[index].versions = versions;
        }
    }

    /// Each version of it to read.
    fn versions(&self) -> impl Iterator<Item = Version> + '_ {
        let count = self.places.first().map_or(1, |all| all.versions.len());
        let most = MOST_READ / self.markup.len().max(1);
        let count = count.min(most.clamp(1, MOST_VERSIONS));
        (0..count).map(move |version| self.version(version, count))
    }

    /// The version at `index` of the `count` that are read.
    fn version(&self, index: usize, count: usize) -> Version {
        let mut version = Version::default();
        // Where each part is, or would be, and the end.
        let mut starts = Vec::with_capacity(self.parts.len() + 1);
        for (part, at) in self.parts.iter().enumerate() {
            let from = version.text.len();
            starts.push(from);
            if self.places[at.place].is_in(index, count) {
                version.text.push_str(&self.markup[at.at.clone()]);
                version.parts.push((from..version.text.len(), part));
            }
        }
        starts.push(version.text.len());
        let places = self.places.iter().map(|place| &place.parts);
        version.places = places
            .map(|parts| starts[parts.start]..starts[parts.end])
            .collect();
        version
    }

    /// Where each string and each template in it is that holds a letter.
    pub(crate) fn strings(&self) -> impl Iterator<Item = Span> + '_ {
        self.strings.iter().map(|(_, string)| string.span())
    }

    /// Where each string, each template and each sum in it is, itself among
    /// them.
    pub(crate) fn written(&self) -> impl Iterator<Item = Span> + '_ {
        self.places
            .iter()
            .filter(|place| place.holds == Holds::Written)
            .map(|place| place.span)
    }

    /// What chooses the sides of each condition in it.
    pub(crate) fn conditions(&self) -> &[&'x Expression<'a>] {
        &self.conditions
    }

    /// Each value in it, in order.
    pub(crate) fn values(&self) -> impl Iterator<Item = &'x Expression<'a>> + '_ {
        self.parts.iter().filter_map(|part| match part.is {
            Is::Value(value, _) => Some(value),
            Is::Spelled(_) => None,
        })
    }

    /// Whether it is markup, rather than another text with a `<` in it.
    pub(crate) fn is_markup(&self) -> bool {
        self.versions().any(|version| version.is_markup())
    }

    /// What a reader sees of it, where `is_settled` says of a value that it is
    /// localized already, or is no text, and `holds_no_text` says so of the
    /// value of an attribute that a reader is not told, by its name.
    pub(crate) fn seen(
        &self,
        is_settled: &dyn Fn(&Expression<'a>) -> bool,
        holds_no_text: &dyn Fn(&str) -> bool,
    ) -> Seen<'x, 'a> {
        self.seen_in(is_settled, holds_no_text, |version| {
            let values: Vec<usize> = version
                .parts
                .iter()
                .filter(|(_, part)| matches!(self.parts[*part].is, Is::Value(..)))
                .map(|(at, _)| at.start)
                .collect();
            read(&version.text, &values)
        })
    }

    /// As [`Self::seen`], where all of it is no markup, but the value of an
    /// attribute a reader is told.
    pub(crate) fn told(&self, is_settled: &dyn Fn(&Expression<'a>) -> bool) -> Seen<'x, 'a> {
        self.seen_in(is_settled, &|_| true, |version| {
            Markup::told(version.text.len())
        })
    }

    /// What a reader sees of it, where each version of it is read as `markup`
    /// does.
    fn seen_in(
        &self,
        is_settled: &dyn Fn(&Expression<'a>) -> bool,
        holds_no_text: &dyn Fn(&str) -> bool,
        markup: impl Fn(&Version) -> Markup,
    ) -> Seen<'x, 'a> {
        let mut found = Found::default();
        for version in self.versions() {
            let markup = markup(&version);
            let mut finder = Finder {
                written: self,
                version: &version,
                markup: &markup,
                last: last_inside(&markup.around),
                is_settled,
                found: &mut found,
            };
            finder.find(holds_no_text);
        }
        let Found {
            lines,
            others,
            mut kept,
            strings,
            shown,
            untold,
        } = found;
        let (lines, others) = (lines.joined(self), others.joined(self));
        let mut texts = lines.at.clone();
        texts.extend(&others.at);
        texts.sort_unstable();
        // One that is told both ways, as a side of a condition chooses.
        texts.dedup();
        // What an element keeps in a text is a part of that.
        kept.sort_unstable();
        kept.dedup();
        kept.retain(|kept| !lines.has(*kept) && !others.has(*kept));
        let loose: BTreeSet<usize> = lines.loose.union(&others.loose).copied().collect();
        Seen {
            texts,
            kept,
            values: loose
                .into_iter()
                .filter_map(|part| match self.parts[part].is {
                    Is::Value(value, _) => Some(value),
                    Is::Spelled(_) => None,
                })
                .collect(),
            strings: strings
                .into_iter()
                .filter_map(|place| {
                    let string = |(at, _): &(usize, _)| at.cmp(&place);
                    let string = self.strings.binary_search_by(string).ok()?;
                    Some(self.strings[string].1)
                })
                // Another version may tell a reader what is in the attribute.
                .filter(|string| !others.has(string.span()))
                .collect(),
            shown,
            untold,
        }
    }

    /// Where the text at `at` of `version` is in the source: a string, or all
    /// that writes it, when nothing else is written there, in any version.
    fn source(&self, version: &Version, at: &Range<usize>) -> Span {
        let part_at = |offset: usize| {
            let part = version.parts.partition_point(|(at, _)| at.end <= offset);
            let (at, part) = &version.parts[part];
            (&self.parts[*part], offset - at.start)
        };
        let (first, last) = (part_at(at.start), part_at(at.end - 1));
        let common = self.common(first.0.place, last.0.place);
        // What a `${…}` or a condition gives starts and ends with that, for
        // what is around it.
        let (start, from) = self.outermost(first.0.place, common).map_or_else(
            || (first.0.start(first.1), first.0.at.start + first.1),
            |place| (place.span.start, self.markup_of(place).start),
        );
        let (end, to) = self.outermost(last.0.place, common).map_or_else(
            || (last.0.end(last.1), last.0.at.start + last.1 + 1),
            |place| (place.span.end, self.markup_of(place).end),
        );
        let place = &self.places[common];
        let whole = self.markup_of(place);
        if place.holds == Holds::Written
            && self.blank_before(from) <= whole.start
            && self.blank_after(to) >= whole.end
        {
            return place.span;
        }
        Span::new(start, end)
    }

    /// Where what `place`, which holds something, writes is in the markup.
    fn markup_of(&self, place: &Place) -> Range<usize> {
        let parts = &self.parts[place.parts.clone()];
        parts[0].at.start..parts[parts.len() - 1].at.end
    }

    /// Where the white space before the offset `at` of the markup starts.
    fn blank_before(&self, at: usize) -> usize {
        let before = &self.markup[..at];
        before.trim_end_matches(is_blank_character).len()
    }

    /// Where the white space after the offset `at` of the markup ends.
    fn blank_after(&self, at: usize) -> usize {
        let after = self.markup[at..].trim_start_matches(is_blank_character);
        self.markup.len() - after.len()
    }

    /// The innermost place that holds what both `one` and `other` do.
    fn common(&self, mut one: usize, mut other: usize) -> usize {
        // A place comes after the one it is in.
        while one != other {
            if one > other {
                one = self.places[one].around;
            } else {
                other = self.places[other].around;
            }
        }
        one
    }

    /// The outermost `${…}` or condition that `place`, in `around`, is or is
    /// in, and that is in `around` itself.
    fn outermost(&self, mut place: usize, around: usize) -> Option<&Place> {
        let mut outermost = None;
        while place != around {
            let at = &self.places[place];
            if at.holds != Holds::Written {
                outermost = Some(at);
            }
            place = at.around;
        }
        outermost
    }

    /// The side of a condition that `side` is or is in, and that is in
    /// `around`, another or the first place, itself; none where `side` is
    /// `around`.
    fn side_in(&self, mut side: usize, around: usize) -> Option<usize> {
        let mut inside = None;
        while side != around {
            inside = Some(side);
            side = self.places[self.places[side].around].side;
        }
        inside
    }
}

impl Spelling<'_, '_> {
    /// Where it is in the source.
    pub(crate) fn span(self) -> Span {
        match self {
            Self::String(literal) => literal.span,
            Self::Template(template, _) => template.span,
        }
    }
}

impl Place {
    /// Whether the version at `index` of the `count` that are read has it.
    /// Where there are more, each stands for every `count`th after it too.
    fn is_in(&self, index: usize, count: usize) -> bool {
        let from = self.versions.start;
        from + (index + count - from % count) % count < self.versions.end
    }
}

impl Version {
    /// Whether it is markup, rather than another text with a `<` in it, such
    /// as `a < b`, `Array<string>`, `open <path>` or `<Select a value>`: it
    /// has the end tag of an element, a start tag with the value of an
    /// attribute, or a tag that is written for nothing else, which is one that
    /// starts it, or one without content.
    fn is_markup(&self) -> bool {
        let text = self.text.as_str();
        let Some(first) = text.find('<') else {
            return false;
        };
        if starts_an_address(&text[..first]) {
            return false;
        }
        let is_at_start = is_blank(&text[..first]);
        text.match_indices('<').any(|(at, _)| {
            let rest = &text[at + 1..];
            let tag = rest.strip_prefix('/').unwrap_or(rest);
            let is_end = tag.len() < rest.len();
            let ends = |ch: char| ch.is_ascii_whitespace() || matches!(ch, '/' | '>' | '<');
            let (name, after) = tag.split_at(tag.find(ends).unwrap_or(tag.len()));
            // No element has a `<` in its name.
            if after.starts_with('<') {
                return false;
            }
            let gives_a_value = || {
                let sign = after.find(['=', '<', '>']);
                sign.is_some_and(|sign| after[sign..].starts_with('='))
                    && (!name.starts_with(VALUE) || starts_a_tag(&text[..at], after))
            };
            let says_so = || {
                let name = name.to_ascii_lowercase();
                let more = after.trim_start_matches(|ch: char| {
                    ch.is_ascii_whitespace() || matches!(ch, '/' | VALUE)
                });
                matches!(name.as_str(), "br" | "hr" | "wbr")
                    || (at == first
                        && is_at_start
                        && (is_one_of(PLAIN, &name) || is_heading_of_a_value(&name))
                        && (more.is_empty() || more.starts_with('>')))
            };
            is_element(name) && (is_end || gives_a_value() || says_so())
        })
    }
}

impl Part<'_, '_> {
    /// Where the character at `offset` of what it writes starts in the source.
    fn start(&self, offset: usize) -> u32 {
        self.run(offset as u64)
            .map_or(self.span.start, |(run, at)| run.0 + at.unwrap_or(0))
    }

    /// Where the character at `offset` of what it writes ends in the source,
    /// the last byte of which is there.
    fn end(&self, offset: usize) -> u32 {
        self.run(offset as u64).map_or(self.span.end, |(run, at)| {
            at.map_or(run.1, |at| run.0 + at + 1)
        })
    }

    /// Where in the source the run is that writes the byte at `offset` of what
    /// the part writes, and which byte of the run writes it, when one does.
    fn run(&self, offset: u64) -> Option<((u32, u32), Option<u32>)> {
        let Is::Spelled(runs) = &self.is else {
            return None;
        };
        let run = runs.get(runs.partition_point(|run| run.input().end() <= offset))?;
        let (input, source) = (run.input(), run.source());
        let at = (input.len() == source.len()).then(|| offset - input.start());
        Some((
            (source.start() as u32, source.end() as u32),
            at.map(|at| at as u32),
        ))
    }
}

impl Seen<'_, '_> {
    /// Whether a reader may see the value of the markup that is at `index`
    /// among its values, where no element keeps it.
    pub(crate) fn shows(&self, index: usize) -> bool {
        self.shown.contains(&index)
    }

    /// Whether the value of the markup that is at `index` among its values is
    /// in an attribute of which nothing says whether a reader is told it, or
    /// is one or more itself.
    pub(crate) fn may_show(&self, index: usize) -> bool {
        self.untold.contains(&index)
    }
}

/// What is found in the versions of markup.
#[derive(Default)]
struct Found {
    /// What elements hold that may hold others: a text there goes on through
    /// inline ones.
    lines: Texts,
    /// What attributes hold, and elements that hold no other.
    others: Texts,
    /// Where each text is that an element keeps.
    kept: Vec<Span>,
    /// The places of the strings that are all in an attribute of which nothing
    /// says whether a reader is told it.
    strings: BTreeSet<usize>,
    /// Which of the values a reader may see, but for those an element keeps.
    shown: BTreeSet<usize>,
    /// Which of them are in such an attribute.
    untold: BTreeSet<usize>,
}

/// Texts, and what is beside them.
#[derive(Default)]
struct Texts {
    /// Where each is in the source.
    at: Vec<Span>,
    /// The parts that are values no text has, and that are not settled.
    loose: BTreeSet<usize>,
}

impl Texts {
    /// These, those that share something as one: a side of a condition may
    /// make a text longer than another does, and a text that goes on through
    /// an element holds what is in that. A value in one is a part of it.
    fn joined(mut self, written: &WrittenMarkup<'_, '_>) -> Self {
        self.at.sort_unstable();
        let mut at: Vec<Span> = Vec::new();
        for text in self.at {
            match at.last_mut() {
                Some(last) if text.start < last.end => last.end = last.end.max(text.end),
                _ => at.push(text),
            }
        }
        self.at = at;
        let mut loose = std::mem::take(&mut self.loose);
        loose.retain(|part| !self.has(written.parts[*part].span));
        self.loose = loose;
        self
    }

    /// Whether one of them, which are in order and share nothing, holds what
    /// is at `span`.
    fn has(&self, span: Span) -> bool {
        let next = self.at.partition_point(|text| text.start <= span.start);
        next.checked_sub(1)
            .is_some_and(|text| span.end <= self.at[text].end)
    }
}

/// The last of the elements in each element, or itself, where `around` says
/// which each one is in, from the second on.
fn last_inside(around: &[usize]) -> Vec<usize> {
    let mut last: Vec<usize> = (0..=around.len()).collect();
    // An element comes after the one it is in.
    for (index, around) in around.iter().enumerate().rev() {
        last[*around] = last[*around].max(last[index + 1]);
    }
    last
}

/// Finds what a reader sees of one version of markup.
struct Finder<'f, 'x, 'a> {
    written: &'f WrittenMarkup<'x, 'a>,
    version: &'f Version,
    /// What the version holds.
    markup: &'f Markup,
    /// The last of the elements in each element, or itself.
    last: Vec<usize>,
    is_settled: &'f dyn Fn(&Expression<'a>) -> bool,
    found: &'f mut Found,
}

impl Finder<'_, '_, '_> {
    /// Find all that a reader sees, and what is in the attributes of which
    /// nothing says whether one is told them, as `holds_no_text` does by the
    /// name of one.
    fn find(&mut self, holds_no_text: &dyn Fn(&str) -> bool) {
        let markup = self.markup;
        let mut line = (0, Vec::new());
        for piece in &markup.pieces {
            let atoms = self.atoms(piece);
            if piece.kept && self.has_a_letter(piece) {
                if let Some((first, last)) = atoms.first().zip(atoms.last()) {
                    let kept = first.at.start..last.at.end;
                    self.found
                        .kept
                        .push(self.written.source(self.version, &kept));
                }
            }
            match piece.place {
                At::Text { line: at, .. } => {
                    if at != line.0 {
                        self.line(&line.1);
                        line = (at, Vec::new());
                    }
                    line.1.extend(atoms);
                }
                At::Alone(_) | At::Attribute => {
                    self.compose(&atoms.iter().collect::<Vec<_>>(), None);
                }
            }
        }
        self.line(&line.1);
        for attribute in &markup.untold {
            // A value there may give an attribute, or many.
            self.note_values(&attribute.at);
            if !holds_no_text(&attribute.name) {
                self.note_values(&attribute.value);
                self.note_strings(&attribute.value);
            }
        }
    }

    /// The parts that `at` of the version has something of, each with where it
    /// is there.
    fn parts_at(&self, at: &Range<usize>) -> &[(Range<usize>, usize)] {
        let parts = &self.version.parts;
        let first = parts.partition_point(|(part, _)| part.end <= at.start);
        let count = parts[first..].partition_point(|(part, _)| part.start < at.end);
        &parts[first..first + count]
    }

    /// Note the values in `at`, a part of an attribute.
    fn note_values(&mut self, at: &Range<usize>) {
        let values = self.parts_at(at).iter().filter_map(|(_, part)| {
            let Is::Value(_, value) = self.written.parts[*part].is else {
                return None;
            };
            Some(value)
        });
        let values: Vec<usize> = values.collect();
        self.found.untold.extend(values);
    }

    /// Note the strings that are all in `at`, the value of an attribute.
    fn note_strings(&mut self, at: &Range<usize>) {
        let places = self
            .parts_at(at)
            .iter()
            .map(|(_, part)| self.written.parts[*part].place)
            .filter(|place| {
                let place = &self.version.places[*place];
                at.start <= place.start && place.end <= at.end
            });
        let places: Vec<usize> = places.collect();
        self.found.strings.extend(places);
    }

    fn has_a_letter(&self, piece: &Piece) -> bool {
        let text = &self.version.text[piece.range.clone()];
        let read = decoded(text, piece.place == At::Attribute);
        read.chars().any(char::is_alphabetic)
    }

    /// What `piece` is made of, but for white space around a value, in order.
    fn atoms(&mut self, piece: &Piece) -> Vec<Atom> {
        let written = self.written;
        let mut atoms = Vec::new();
        let mut shown = Vec::new();
        for (part_at, index) in self.parts_at(&piece.range) {
            let part = &written.parts[*index];
            let mut at = part_at.start.max(piece.range.start)..part_at.end.min(piece.range.end);
            let is = if let Is::Value(value, place) = part.is {
                if !piece.kept {
                    shown.push(place);
                }
                if piece.kept || (self.is_settled)(value) {
                    AtomIs::Settled
                } else {
                    AtomIs::Loose
                }
            } else {
                let text = &self.version.text[at.clone()];
                at.start += space_before(text);
                let text = text.trim_ascii();
                at.end = at.start + text.len();
                if text.is_empty() {
                    continue;
                }
                let read = decoded(text, piece.place == At::Attribute);
                if !piece.kept && read.chars().any(char::is_alphabetic) {
                    AtomIs::Text
                } else {
                    AtomIs::Mark
                }
            };
            atoms.push(Atom {
                at,
                part: *index,
                side: written.places[part.place].side,
                element: piece.place.element().unwrap_or(0),
                is,
            });
        }
        self.found.shown.extend(shown);
        atoms
    }

    /// Find the texts of a line, which is made of `atoms`. The words an
    /// element holds itself make one text of all it holds there; without any,
    /// each inline element in it is read by itself.
    fn line(&mut self, atoms: &[Atom]) {
        let texts = atoms.iter().filter(|atom| atom.is == AtomIs::Text);
        let mut holders: Vec<usize> = texts.map(|atom| atom.element).collect();
        holders.sort_unstable();
        // An element comes before what is in it.
        let mut outermost: Vec<usize> = Vec::new();
        for holder in holders {
            if outermost
                .last()
                .is_none_or(|before| self.last[*before] < holder)
            {
                outermost.push(holder);
            }
        }
        let mut held: BTreeMap<usize, Vec<&Atom>> = BTreeMap::new();
        for atom in atoms {
            let next = outermost.partition_point(|holder| *holder <= atom.element);
            let holder = next.checked_sub(1).map(|index| outermost[index]);
            match holder.filter(|holder| atom.element <= self.last[*holder]) {
                Some(holder) => held.entry(holder).or_default().push(atom),
                None => note_loose(&mut self.found.lines, atom),
            }
        }
        for (holder, atoms) in held {
            self.compose(&atoms, Some(holder));
        }
    }

    /// Find the texts of `atoms`, which are in the element `holder` when one
    /// may hold others.
    fn compose(&mut self, atoms: &[&Atom], holder: Option<usize>) {
        let written = self.written;
        let Some((first, last)) = atoms.first().zip(atoms.last()) else {
            return;
        };
        // The innermost side of a condition that holds them all, or the first
        // place: around it, nothing is beside the side they are in.
        let side = written.places[written.common(first.side, last.side)].side;
        let own = atoms.iter().filter(|atom| atom.side == side);
        let values = own.clone().filter(|atom| atom.is == AtomIs::Loose).count();
        let conditions: BTreeSet<Option<usize>> = atoms
            .iter()
            .filter(|atom| atom.is == AtomIs::Text)
            .filter_map(|atom| written.side_in(atom.side, side))
            .map(|side| written.places[side].holds.condition())
            .collect();
        let is_one = own.clone().any(|atom| atom.is == AtomIs::Text)
            || (!conditions.is_empty() && values + conditions.len() > 1);
        let text = is_one.then(|| written.source(self.version, &self.range(atoms, holder)));
        let found = match holder {
            Some(_) => &mut self.found.lines,
            None => &mut self.found.others,
        };
        if let Some(text) = text {
            found.at.push(text);
            return;
        }
        for atom in own {
            note_loose(found, atom);
        }
        let sides = atoms.chunk_by(|one, other| {
            written.side_in(one.side, side) == written.side_in(other.side, side)
        });
        for atoms in sides {
            if atoms[0].side != side {
                self.compose(atoms, holder);
            }
        }
    }

    /// Where the text `atoms` make is in the version, with the tags of the
    /// inline elements in it, which are those in `holder`.
    fn range(&self, atoms: &[&Atom], holder: Option<usize>) -> Range<usize> {
        let (first, last) = (atoms[0], atoms[atoms.len() - 1]);
        let inside = |atom: &Atom| {
            let mut inside = None;
            let mut element = atom.element;
            while holder.is_some_and(|holder| element != holder) {
                inside = Some(&self.markup.elements[element - 1]);
                element = self.markup.around[element - 1];
            }
            inside
        };
        let start = inside(first).map_or(first.at.start, |element| element.start);
        start..inside(last).map_or(last.at.end, |element| element.end)
    }
}

/// Note `atom` as no part of a text, if it is a value that is not settled.
fn note_loose(texts: &mut Texts, atom: &Atom) {
    if atom.is == AtomIs::Loose {
        texts.loose.insert(atom.part);
    }
}

impl Holds {
    /// The condition a side is of.
    fn condition(self) -> Option<usize> {
        match self {
            Self::Side(condition) => Some(condition),
            Self::Written | Self::Value => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use oxc_allocator::Allocator;
    use oxc_parser::Parser;

    use super::*;
    use crate::grammar::Grammar;
    use crate::limits::tests::generous;

    /// Hand the expression `source` to `check`, with what it is read with.
    fn with_reading<T>(source: &str, check: impl FnOnce(&Expression<'_>, &Reading<'_>) -> T) -> T {
        let arena = Allocator::default();
        let expression = Parser::new(&arena, source, Grammar::TsModule.source_type())
            .parse_expression()
            .unwrap_or_else(|errors| panic!("{source} is an expression: {errors:?}"));
        let reading = Reading {
            source,
            limits: &generous(),
            is_raw: &|tag| tag.span().source_text(source) == "String.raw",
        };
        check(&expression, &reading)
    }

    /// Read what the expression `source` writes, and hand it to `check`.
    fn with_written<T>(source: &str, check: impl FnOnce(Option<&WrittenMarkup<'_, '_>>) -> T) -> T {
        with_reading(source, |expression, reading| {
            check(WrittenMarkup::of(expression, reading).as_ref())
        })
    }

    /// Read what the tag of the template `source` is given, and hand it to
    /// `check`.
    fn with_tagged<T>(source: &str, check: impl FnOnce(&WrittenMarkup<'_, '_>) -> T) -> T {
        with_reading(source, |expression, reading| {
            let Expression::TaggedTemplateExpression(tagged) = expression else {
                panic!("{source} has a tag");
            };
            check(&WrittenMarkup::of_template(&tagged.quasi, reading))
        })
    }

    /// Whether `value` is a call of `intent()`, whose value is localized.
    fn is_localized(value: &Expression<'_>) -> bool {
        matches!(
            transparent(value),
            Expression::CallExpression(call)
                if matches!(&call.callee, Expression::Identifier(name) if name.name == "intent")
        )
    }

    /// Whether the attribute `name` holds no text.
    fn holds_no_text(name: &str) -> bool {
        name == "class"
    }

    /// What a reader sees of what `source` writes, as the source has it: each
    /// text, and each value by itself, after a `=`.
    fn seen(source: &str) -> Vec<String> {
        with_written(source, |written| {
            seen_in(written.expect("it writes a string"), source)
        })
    }

    fn seen_in(written: &WrittenMarkup<'_, '_>, source: &str) -> Vec<String> {
        listed(&written.seen(&is_localized, &holds_no_text), source)
    }

    /// Each text of `seen`, and each value by itself, after a `=`.
    fn listed(seen: &Seen<'_, '_>, source: &str) -> Vec<String> {
        let texts = seen
            .texts
            .iter()
            .map(|text| text.source_text(source).to_owned());
        let values = seen
            .values
            .iter()
            .map(|value| format!("={}", value.span().source_text(source)));
        texts.chain(values).collect()
    }

    fn check(rows: &[(&str, &[&str])]) {
        for (source, expected) in rows {
            assert_eq!(seen(source), *expected, "{source}");
        }
    }

    #[test]
    fn each_text_and_attribute_is_a_text_of_its_own() {
        check(&[
            (
                "`<h1>Drafts</h1><button title=\"Close\">Add</button>`",
                &["Drafts", "Close", "Add"],
            ),
            ("'<li>One<li>Two'", &["One", "Two"]),
            ("'One<br>Two'", &["One", "Two"]),
            (
                "'<textarea placeholder=Note>Draft</textarea>'",
                &["Note", "Draft"],
            ),
            (
                "`<svg><title>Logo</title><path d='M0 0'/></svg>`",
                &["Logo"],
            ),
            ("'<hr>'", &[]),
            ("'&times;'", &[]),
            (
                "'<style>p { color: red }</style><script>go()</script>'",
                &[],
            ),
            ("'<!-- Later --><p class=Lead data-x=Hint></p>'", &[]),
        ]);
    }

    #[test]
    fn a_text_goes_on_through_inline_elements() {
        check(&[
            (
                "`<p>Read the <a href='/docs' title='Hint'>guide</a> first.</p>`",
                &[
                    "Read the <a href='/docs' title='Hint'>guide</a> first.",
                    "Hint",
                ],
            ),
            ("'<p><b>Note</b> that</p>'", &["<b>Note</b> that"]),
            ("'<p>Ask <b><i>Ada</i></b></p>'", &["Ask <b><i>Ada</i></b>"]),
            // An end tag left out.
            ("'<p>Ask <b>Ada<p>Now'", &["Ask <b>Ada", "Now"]),
            ("'<p>Ask <b>Ada</p>'", &["Ask <b>Ada"]),
            ("'Ask <b>Ada'", &["'Ask <b>Ada'"]),
            // An element with no words of its own holds none of the line.
            ("'<i class=dot></i> Save'", &["Save"]),
        ]);
    }

    #[test]
    fn each_inline_element_is_read_through() {
        let names = "a abbr acronym b bdi bdo big cite code data del dfn em font i ins kbd mark \
                     nobr q s samp small span strike strong sub sup time tt u var";
        for name in names.split(' ') {
            let text = format!("Read <{name}>this</{name}> first");
            assert_eq!(seen(&format!("'<p>{text}</p>'")), [text]);
        }
        // One without an end tag, where a word may break.
        assert_eq!(seen("'<p>In<wbr>box</p>'"), ["In<wbr>box"]);
    }

    #[test]
    fn inline_elements_with_no_text_around_them_hold_a_text_each() {
        check(&[
            (
                "'<nav><a>Home</a> | <a>About us</a></nav>'",
                &["Home", "About us"],
            ),
            (
                "'<a><span>Start here</span> <span>Read <b>this</b> first</span></a>'",
                &["Start here", "Read <b>this</b> first"],
            ),
            // One is around the other.
            (
                "'<a>Ask <span>Ada</span></a> <i>Now</i>'",
                &["Ask <span>Ada</span>", "Now"],
            ),
        ]);
    }

    #[test]
    fn a_tag_that_is_not_inline_ends_a_text() {
        check(&[
            (
                "'<a>Intro<div>Title</div> and more</a>'",
                &["Intro", "Title", "and more"],
            ),
            // So does the end of one that HTML implies.
            (
                "'<a>Intro<div>Title</a> and more'",
                &["Intro", "Title", "and more"],
            ),
            ("'<button><svg></svg> Save</button>'", &["Save"]),
            // The start tag is written elsewhere.
            ("'Drafts</h2>None yet'", &["Drafts", "None yet"]),
        ]);
    }

    #[test]
    fn a_value_in_a_text_is_a_part_of_it() {
        check(&[
            (
                "`<p>You have ${count} items</p>`",
                &["You have ${count} items"],
            ),
            (
                "`<h2>Users (${users.length})</h2>`",
                &["Users (${users.length})"],
            ),
            ("`<td>${size} kg</td>`", &["${size} kg"]),
            ("`<p><b>${count}</b> items</p>`", &["<b>${count}</b> items"]),
            ("`<p> Seats: ${count} </p>`", &["Seats: ${count}"]),
            ("`<img alt=\"Photo of ${name}\">`", &["Photo of ${name}"]),
            (
                "`<p>Hello, ${intent('Ada')}</p>`",
                &["Hello, ${intent('Ada')}"],
            ),
            (
                "'<p>You have ' + count + ' items</p>'",
                &["You have ' + count + ' items"],
            ),
        ]);
    }

    #[test]
    fn a_value_by_itself_is_no_text() {
        check(&[
            (
                "`<td>${user.name}</td><td>${user.age}</td>`",
                &["=user.name", "=user.age"],
            ),
            ("`<b>Name:</b> ${name}`", &["Name:", "=name"]),
            ("`<p title=\"${hint}\"></p>`", &["=hint"]),
            ("`<h1>${intent('Drafts')}</h1>`", &[]),
            ("`<h1>${intent('Drafts')}: ${count}</h1>`", &["=count"]),
            // A reader sees none of these.
            (
                "`<${tag} class=\"${name}\" ${attributes} data-x=${x}></${tag}>`",
                &[],
            ),
            ("`<style>${css}</style><!-- ${note} -->`", &[]),
        ]);
    }

    #[test]
    fn an_element_a_value_names_holds_what_is_in_it() {
        check(&[
            ("`<${tag}>Save</${tag}>`", &["Save"]),
            ("`<${tag}/>Save`", &["Save"]),
            ("`<${library}-button>Save</${library}-button>`", &["Save"]),
        ]);
    }

    #[test]
    fn numbers_that_are_added_first_are_one_value() {
        check(&[
            ("'<b>' + (count + 1) + '</b>'", &["=(count + 1)"]),
            ("count + 1 + '<b></b>'", &["=count + 1"]),
            ("count + '<b></b>' + 1", &["=count", "=1"]),
            ("(count < 'b') + '<p>Save</p>'", &["Save", "=(count < 'b')"]),
        ]);
    }

    #[test]
    fn a_side_of_a_condition_is_a_text_where_nothing_is_beside_it() {
        check(&[
            (
                "`<p>${open ? 'Open' : 'Closed'}</p>`",
                &["'Open'", "'Closed'"],
            ),
            (
                "`<p>${a ? 'One' : b ? `Two` : c || 'Three'}</p>`",
                &["'One'", "`Two`", "'Three'", "=c"],
            ),
            (
                "`<i title=\"${open ? 'Close' : 'Open'}\"></i>`",
                &["'Close'", "'Open'"],
            ),
            ("`<p>${open && 'Open'}</p>`", &["'Open'"]),
            ("(open ? '<p>Open</p>' : '') || html", &["Open", "=html"]),
            ("`<p>${name ?? 'Nobody'}</p>`", &["'Nobody'", "=name"]),
            ("open ? '<p>Open</p>' : html", &["Open", "=html"]),
            (
                "`<p>${open ? `<b>Open ${count}</b>` : '<i>Closed</i>'}</p>`",
                &["Open ${count}", "Closed"],
            ),
            (
                "`<p>${intent('Total')}: ${few ? 'few' : 'many'}</p>`",
                &["'few'", "'many'"],
            ),
            ("`<p>${open ? '×' : ''}</p>`", &[]),
        ]);
    }

    #[test]
    fn a_condition_beside_words_or_a_value_is_a_part_of_a_text() {
        check(&[
            (
                "`<p>${count} ${count === 1 ? 'item' : 'items'}</p>`",
                &["${count} ${count === 1 ? 'item' : 'items'}"],
            ),
            (
                "`<p>${count} item${count === 1 ? '' : 's'} left</p>`",
                &["${count} item${count === 1 ? '' : 's'} left"],
            ),
            (
                "'<p>Status: ' + (open ? 'open' : 'closed') + '</p>'",
                &["Status: ' + (open ? 'open' : 'closed')"],
            ),
            (
                "`<p>${a ? 'Open' : 'Closed'} ${b ? 'now' : 'later'}</p>`",
                &["${a ? 'Open' : 'Closed'} ${b ? 'now' : 'later'}"],
            ),
            // Its tags are in one, and the text around it.
            (
                "`<p>${a ? '<b>' : ''}Note${a ? '</b>' : ''} that</p>`",
                &["${a ? '<b>' : ''}Note${a ? '</b>' : ''} that"],
            ),
            // One side alone makes a text of what is beside it, which is all
            // that the sum writes.
            (
                "'(' + count + ' ' + (few ? 'few' : '×')",
                &["'(' + count + ' ' + (few ? 'few' : '×')"],
            ),
            (
                "(few ? '×' : 'few') + ' ' + count + ')'",
                &["(few ? '×' : 'few') + ' ' + count + ')'"],
            ),
        ]);
    }

    #[test]
    fn each_side_of_a_condition_is_read_by_itself() {
        check(&[
            // One side keeps what is in the element, and the other does not.
            (
                "`<p>${mine ? '<b translate=\"no\">' : '<b>'}${intent('Ada')}</b> wrote</p>`",
                &["${mine ? '<b translate=\"no\">' : '<b>'}${intent('Ada')}</b> wrote"],
            ),
            (
                "`<input type=\"${last ? 'submit' : 'reset'}\" value=\"Save\">`",
                &["Save"],
            ),
            (
                "`<button ${open ? 'title' : 'aria-label'}=\"Close\">×</button>`",
                &["Close"],
            ),
            (
                "`<p ${open ? 'title=' : 'class='}${open ? '\"Close\"' : '\"b\"'}>Bye</p>`",
                &["Close", "Bye"],
            ),
            // Told as an attribute, or as a text.
            (
                "`${open ? '<i title=\"' : '<p>'}Close${open ? '\"></i>' : '</p>'}`",
                &["Close"],
            ),
            // What `&&` writes may not be there.
            ("`<b ${mine && 'translate=\"no\"'}>Ada</b>`", &["Ada"]),
            (
                "`<i ${open ? 'class=\"a\"' : low ? 'lang=\"en\"' : 'title=\"Hint\"'}></i>`",
                &["Hint"],
            ),
        ]);
    }

    #[test]
    fn a_side_in_another_is_read_with_that() {
        check(&[
            (
                "`<p>${a ? `<i ${b ? 'title' : 'lang'}=\"One\">${c ? 'Two' : 'Three'}</i>` : 'Four'}</p>`",
                &["One", "'Two'", "'Three'", "'Four'"],
            ),
            (
                "`<b ${a ? (b ? 'class' : 'lang') : c ? 'dir' : 'title'}=\"One\"></b>`",
                &["One"],
            ),
            // The second has fewer sides than the first.
            (
                "`<b ${a ? 'class' : b ? 'lang' : 'title'}=\"One\"></b>${c ? 'Two' : 'Three'}`",
                &["One", "'Two'", "'Three'"],
            ),
            // The first has fewer than the second, which are all read, and
            // with one of the first.
            (
                "`${a ? '<li>One' : '<li>Two'}${b ? '<li>Three' : c ? '<li>Four' : '<li>Five'}`",
                &["One", "Two", "Three", "Four", "Five"],
            ),
            (
                "`<img alt=${a ? 'One' : 'Two'} class=${b ? 'x' : c ? 'y' : 'z'}>`",
                &["'One'", "'Two'"],
            ),
        ]);
    }

    #[test]
    fn a_value_that_another_stands_in_for_writes_something() {
        // So the class is never what the picture shows.
        check(&[
            (
                "`<img alt=${name || 'Logo'} class=Big>`",
                &["'Logo'", "=name"],
            ),
            (
                "`<img alt=${name ?? 'Logo'} class=Big>`",
                &["'Logo'", "=name"],
            ),
        ]);
    }

    #[test]
    fn a_side_past_the_versions_that_are_read_is_read_with_another() {
        // As many as are read, one more, and twice as many and one more.
        for count in [64, 65, 129] {
            let sides: Vec<String> = (0..count)
                .map(|at| format!("a === {at} ? '<li>Item {at}</li>' : "))
                .collect();
            let source = format!("`<ul>${{{}'<li>None</li>'}}</ul>`", sides.concat());
            let mut expected: Vec<String> = (0..count).map(|at| format!("Item {at}")).collect();
            expected.push("None".to_owned());
            assert_eq!(seen(&source), expected, "{count}");
            let versions = with_written(&source, |written| written.map(|it| it.versions().count()));
            assert_eq!(versions, Some(MOST_VERSIONS), "{count}");
        }
    }

    #[test]
    fn fewer_versions_of_a_long_markup_are_read_and_all_of_its_sides() {
        let sides: Vec<String> = (0..20)
            .map(|at| format!("a === {at} ? '<li>Item {at}</li>' : "))
            .collect();
        let long = "-".repeat(MOST_READ / 8);
        let source = format!(
            "`<i>{long}</i><ul>${{{}'<li>None</li>'}}</ul>`",
            sides.concat()
        );
        let versions = with_written(&source, |written| written.map(|it| it.versions().count()));
        assert_eq!(versions, Some(7));
        let mut expected: Vec<String> = (0..20).map(|at| format!("Item {at}")).collect();
        expected.push("None".to_owned());
        assert_eq!(seen(&source), expected);
    }

    #[test]
    fn texts_that_share_something_are_one() {
        check(&[
            // The second line is in the element the first ends with.
            (
                "'<p>Contact us <span>by phone<br>or mail</span></p>'",
                &["Contact us <span>by phone<br>or mail</span>"],
            ),
            // One side has the tag that makes two of them.
            (
                "`<p>One${two ? '</p><p>' : ' and '}two</p>`",
                &["One${two ? '</p><p>' : ' and '}two"],
            ),
            // The value is by itself where a side has nothing.
            (
                "`<p>${name}${admin ? ' (admin)' : ''}</p>`",
                &["${name}${admin ? ' (admin)' : ''}"],
            ),
            (
                "`<p>${count} ${few ? 'few' : many}</p>`",
                &["${count} ${few ? 'few' : many}"],
            ),
            // What an attribute holds is no part of the text around it.
            (
                "`<p>Read <a title=\"${hint}\">this</a></p>`",
                &["Read <a title=\"${hint}\">this</a>", "=hint"],
            ),
            // They only touch.
            ("'<i>One</i><i>Two</i>'", &["One", "Two"]),
            (
                "`<p>One${two ? ' of<br>' : ' or<br>'}two</p>`",
                &["One${two ? ' of<br>' : ' or<br>'}", "two"],
            ),
        ]);
    }

    #[test]
    fn a_value_a_reader_is_told_is_a_text_whatever_is_in_it() {
        for (source, expected) in [
            ("'Close it'", vec!["'Close it'"]),
            ("' \"Open\" > it'", vec!["' \"Open\" > it'"]),
            ("'<b>Close</b> it'", vec!["'<b>Close</b> it'"]),
            ("open ? 'Close it' : 'open'", vec!["'Close it'", "'open'"]),
            ("open && 'close'", vec!["'close'"]),
            ("`Open ${name}`", vec!["`Open ${name}`"]),
            (
                "`${few ? 'One' : 'All'} of ${count}`",
                vec!["`${few ? 'One' : 'All'} of ${count}`"],
            ),
            ("open ? intent('Close it') : 'open'", vec!["'open'"]),
            // A value by itself, and what holds no letter.
            ("open ? label : '×'", vec!["=label"]),
        ] {
            let told = with_written(source, |written| {
                let written = written.expect("it writes a string");
                listed(&written.told(&is_localized), source)
            });
            assert_eq!(told, expected, "{source}");
        }
    }

    #[test]
    fn a_tag_gives_an_attribute_the_value_itself() {
        for (source, expected) in [
            // With a space, a quote or a sign in it, a page would end the value
            // there.
            (
                "html`<i title=${open ? 'Close it' : 'Open it'}></i>`",
                vec!["=open ? 'Close it' : 'Open it'"],
            ),
            (
                "html`<i title=${'\"Open\" > it'}>Hi</i>`",
                vec!["Hi", "='\"Open\" > it'"],
            ),
            ("html`<i title = ${'Open it'}></i>`", vec!["='Open it'"]),
            ("html`<i title=${label}></i>`", vec!["=label"]),
            // What one side does not give is no part of what comes after.
            (
                "html`<i title=${open && 'Close it'} class=\"Big one\">Hi</i>`",
                vec!["Hi", "=open && 'Close it'"],
            ),
            // One in a tag that an earlier part of the template starts, and
            // one after signs that are in quotes.
            (
                "html`<i id=${id} title=${'Open it'}></i>`",
                vec!["='Open it'"],
            ),
            (
                "html`<i class=\"[&>svg]:p-1\" title=${'Open it'}/>`",
                vec!["='Open it'"],
            ),
            (
                "html`<i class='it\"s >' title=${'Open it'}\n></i>`",
                vec!["='Open it'"],
            ),
            // What comes right after it, or before it, is a part of the value.
            (
                "html`<i title=${'Open'}-now id=a>Hi</i>`",
                vec!["${'Open'}-now", "Hi"],
            ),
            (
                "html`<i title=${'Open'}/now>Hi</i>`",
                vec!["${'Open'}/now", "Hi"],
            ),
            (
                "html`<i title=${'Open'}${'It'}>Hi</i>`",
                vec!["${'Open'}${'It'}", "Hi"],
            ),
            (
                "html`<i title=a=${'Open'}>Hi</i>`",
                vec!["a=${'Open'}", "Hi"],
            ),
            (
                "html`<i title=\"State=${open ? 'Open' : 'Closed'}\"></i>`",
                vec!["State=${open ? 'Open' : 'Closed'}"],
            ),
            // In quotes, and in a text, it is a part of what is there.
            ("html`<i title=\"${'Open it'}\"></i>`", vec!["'Open it'"]),
            (
                "html`<p>${open ? 'Open' : 'Closed'}</p>`",
                vec!["'Open'", "'Closed'"],
            ),
            (
                "html`<p>State=${open ? 'Open' : 'Closed'}</p>`",
                vec!["State=${open ? 'Open' : 'Closed'}"],
            ),
            (
                "html`<p>= ${open ? 'open' : 'closed'}</p>`",
                vec!["'open'", "'closed'"],
            ),
        ] {
            assert_eq!(
                with_tagged(source, |written| seen_in(written, source)),
                expected,
                "{source}"
            );
        }
        // Without a tag, all of it is markup.
        check(&[(
            "`<i title=${open ? 'Close it' : 'Open'}></i>`",
            &["Close", "'Open'"],
        )]);
    }

    #[test]
    fn a_text_that_is_all_a_string_writes_is_the_string() {
        check(&[
            ("'Loading'", &["'Loading'"]),
            ("' Loading\\n'", &["' Loading\\n'"]),
            ("`Loading ${name}`", &["`Loading ${name}`"]),
            ("'Loading ' + name", &["'Loading ' + name"]),
            ("`<p>${'Loading'}</p>`", &["'Loading'"]),
            ("`<p>${'Loading ' + name}</p>`", &["'Loading ' + name"]),
            (
                "`<p>${'Loading ' + name} now</p>`",
                &["${'Loading ' + name} now"],
            ),
            // It starts and ends with a condition, one side of which has a tag.
            (
                "`${mine ? '<b>You</b>' : name} wrote ${old ? '<i>this</i>' : 'that'}`",
                &["`${mine ? '<b>You</b>' : name} wrote ${old ? '<i>this</i>' : 'that'}`"],
            ),
            ("('Loading' as string)", &["'Loading'"]),
        ]);
    }

    #[test]
    fn a_text_is_where_the_source_spells_it() {
        check(&[
            (
                "'<p>\\n  \\x48ello \\u{1f600}</p>'",
                &["\\x48ello \\u{1f600}"],
            ),
            ("`<p>\u{e9}t\u{e9}</p>`", &["\u{e9}t\u{e9}"]),
            ("'<p>a\\\nb</p>'", &["a\\\nb"]),
            ("String.raw`<p>C:\\new</p>`", &["C:\\new"]),
            ("String.raw`<p>\\n</p>`", &["\\n"]),
            // The value has a line feed for each line end, so where the text is
            // in it is not where the source has it.
            (
                "String.raw`<p>\r\nSave</p>${a}`",
                &["<p>\r\nSave</p>", "=a"],
            ),
            // A lone surrogate is no text, and where the rest is, is not known.
            ("'<p>\\ud800</p>'", &[]),
            ("'<p>\\ud800 Hello</p>'", &["'<p>\\ud800 Hello</p>'"]),
        ]);
    }

    #[test]
    fn what_an_element_keeps_is_no_text_unless_it_is_in_one() {
        let kept = |source: &str| {
            with_written(source, |written| {
                let seen = written
                    .expect("it writes a string")
                    .seen(&is_localized, &holds_no_text);
                let kept = seen
                    .kept
                    .iter()
                    .map(|text| text.source_text(source).to_owned());
                (
                    kept.collect::<Vec<_>>(),
                    seen.texts.len(),
                    seen.values.len(),
                )
            })
        };
        for (source, expected, texts) in [
            (
                "`<b translate='no'>Acme ${year}</b>`",
                vec!["Acme ${year}"],
                0,
            ),
            ("`<i translate='no' title='Acme'></i>`", vec!["Acme"], 0),
            ("`<b translate='no'>${name}</b>`", vec![], 0),
            ("`<b translate='no'>Acme</b> <i>Docs</i>`", vec!["Acme"], 1),
            // It is kept once, however many sides a condition has.
            (
                "`<b translate='no'>Acme</b><hr class=${a ? 'x' : 'y'}><b translate='no'>Beta</b>`",
                vec!["Acme", "Beta"],
                0,
            ),
            // One side of a condition has a reader told of it.
            (
                "`<i ${a ? 'translate=no' : ''} title='Acme'></i>`",
                vec![],
                1,
            ),
            // It is a part of a sentence.
            ("`<p>Ask <b translate='no'>Acme</b> now</p>`", vec![], 1),
            // So it is after another text in that, which ends before it.
            (
                "`<p>Ask <a title='Help'>us</a> at <b translate='no'>Acme</b></p>`",
                vec![],
                2,
            ),
        ] {
            assert_eq!(
                kept(source),
                (expected.into_iter().map(str::to_owned).collect(), texts, 0),
                "{source}"
            );
        }
    }

    #[test]
    fn only_what_a_reader_may_see_is_shown() {
        let shown = |source: &str| {
            with_written(source, |written| {
                let written = written.expect("it writes a string");
                let seen = written.seen(&is_localized, &holds_no_text);
                (0..written.values().count())
                    .map(|index| seen.shows(index))
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(
            shown("`<p class=${a} title=${b}>${c}<style>${d}</style>${e ? f : 'x'}</p>`"),
            [false, true, true, false, true]
        );
        assert_eq!(shown("`<p translate=no>${a}</p>`"), [false]);
    }

    /// What is in an attribute of which nothing says whether a reader is told
    /// it, in what `written` writes: each string and each value.
    fn untold(written: &WrittenMarkup<'_, '_>, source: &str) -> Vec<String> {
        let seen = written.seen(&is_localized, &holds_no_text);
        let strings = seen.strings.iter().map(|string| string.span());
        let values = written.values().enumerate();
        let values = values.filter(|(index, _)| seen.may_show(*index));
        let values = values.map(|(_, value)| value.span());
        let all = strings.chain(values);
        all.map(|span| span.source_text(source).to_owned())
            .collect()
    }

    #[test]
    fn what_is_written_for_an_attribute_that_may_hold_a_text_is_told_apart() {
        let html = |source: &str| {
            with_written(source, |written| {
                untold(written.expect("it writes a string"), source)
            })
        };
        for (source, expected) in [
            (
                "`<my-tip text=\"${open ? 'Close it' : `Open ${it}`}\">Hint</my-tip>`",
                vec!["'Close it'", "`Open ${it}`", "it"],
            ),
            (
                "'<my-tip text=\"' + 'Open it' + '\" at=\"' + at + '\">'",
                vec!["'Open it'", "at"],
            ),
            // It gives one attribute, or many.
            (
                "`<my-tip ${given} ...${rest}=\"a\">`",
                vec!["given", "rest"],
            ),
            // A part of the value alone, and one that holds more than that.
            ("`<my-tip text=\"Open ${'it'} now\">`", vec!["'it'"]),
            ("`<my-tip ${open ? 'text=\"Open it\"' : ''}>`", vec![]),
            ("'<my-tip text=\"' + 'Open it\">Hint</my-tip>'", vec![]),
            // Neither holds one: a reader is told the first.
            (
                "`<i title=\"${'Hint'}${a}\" class=\"${'Big one'}${b}\"></i>`",
                vec![],
            ),
            // One side of the condition says that a reader is told the last.
            (
                "`<input type=\"${last ? 'submit' : 'text'}\" value=\"${'Save it'}\">`",
                vec!["'submit'", "'text'"],
            ),
            // Nor does the name of an attribute, or what is in no tag.
            ("`<i ${big ? 'hidden' : 'inert'}>${a}${'Hi'}</i>`", vec![]),
            ("`<my-tip text=\"${'1'}\">`", vec![]),
        ] {
            assert_eq!(html(source), expected, "{source}");
        }
        let source = "html`<my-list .items=${[{ name: 'One' }]} text=${'Two'}></my-list>`";
        assert_eq!(
            with_tagged(source, |written| untold(written, source)),
            ["[{ name: 'One' }]", "'Two'"]
        );
    }

    #[test]
    fn each_string_that_holds_a_letter_is_listed() {
        let source = "`<b>${a ? 'One' : '1'}</b>` + '<' + `${b}` + `${'Two'}`";
        let listed: Vec<String> = with_written(source, |written| {
            let strings = written.expect("it writes a string").strings();
            strings
                .map(|string| string.source_text(source).to_owned())
                .collect()
        });
        assert_eq!(listed, ["`<b>${a ? 'One' : '1'}</b>`", "'One'", "'Two'"]);
    }

    #[test]
    fn a_part_of_what_is_written_is_found_as_it_is_written() {
        let has_a_sign = |source: &str| {
            with_reading(source, |expression, reading| {
                reading.spells_any(expression, &mut |text| text.contains('<'))
            })
        };
        for source in [
            "'a <'",
            "'\\x3c'",
            "a + '<'",
            "`${a ? '<' : ''}`",
            "(a ? '<' : '') || b",
            "a && '<'",
            "String.raw`<\\u`",
        ] {
            assert!(has_a_sign(source), "{source}");
        }
        for source in ["'a'", "a < b", "'<' && a", "String.raw`\\x3c`", "a('<')"] {
            assert!(!has_a_sign(source), "{source}");
        }
    }

    #[test]
    fn a_call_or_a_name_writes_nothing() {
        for source in [
            "html",
            "render('<p>Hello</p>')",
            "a + b",
            "a ? b : c",
            "a && b",
            "1",
        ] {
            assert!(
                with_written(source, |written| written.is_none()),
                "{source}"
            );
        }
        for source in ["''", "``", "a + ''", "a ? b : 'c'", "a || 'b'", "`${a}`"] {
            assert!(
                with_written(source, |written| written.is_some()),
                "{source}"
            );
        }
        // What a condition only asks is not given.
        assert!(with_written("'a' && b", |written| written.is_none()));
    }

    #[test]
    fn what_is_read_as_markup_has_a_tag_of_an_element() {
        let is_markup = |source: &str| {
            with_written(source, |written| {
                written.is_some_and(WrittenMarkup::is_markup)
            })
        };
        for source in [
            "'<div>'",
            "' <ul>'",
            "'<a>'",
            "'<button >'",
            "'<option>Choose it'",
            "'<img/>'",
            "'<div'",
            "`<div ${attributes}>`",
            "'</div>'",
            "'Press <kbd>K</kbd>'",
            "'Hello <b class=\"name\">'",
            "'One<br>two'",
            "'One <BR/> two'",
            "'One<hr>two'",
            "'super<wbr>long'",
            "'<path d=\"M0 0\"/>'",
            "'<user-card></user-card>'",
            "'<user-card name=\"Ada\">'",
            "'See <my-link to=x>'",
            "'<linearGradient id=\"a\">'",
            "'<TABLE BORDER=1>'",
            "'<LI>One'",
            "'<img src=\"data:image/svg+xml,<svg>\">'",
            "'Data: <b>12</b>'",
            "'<a href=\"' + url",
            "`${a ? '<b>Ada</b>' : 'Array<string>'}`",
            "'<div class=\"' + name + '\">'",
            "`<h${level}>`",
            "`<${tag}>Hello</${tag}>`",
            "`<${tag} class=\"card\">`",
            "`Hello <${tag} title=\"a > b\">`",
            "`<${tag} ${rest} .value=${a} ?hidden=${b} @click=${c} xlink:href=d data-x_1=e/>`",
            "`<${library}-button>Hello</${library}-button>`",
            "`Hello ${a ? '<b>Ada</b>' : ''}`",
            "'\\x3cb>'",
        ] {
            assert!(is_markup(source), "{source}");
        }
        for source in [
            "'Hello'",
            "'a < b'",
            "'a <b'",
            "'Array<string>'",
            "'List<object>'",
            "'open <path>'",
            "'<path>'",
            "'<source> <target>'",
            "'clone <repo-url>'",
            "'<repo-url>'",
            // Its words are no attributes.
            "'<Select a value>'",
            "'<select a value>'",
            "'<code here>'",
            "'<a valid name>'",
            "'<I agree>'",
            "'<b ok'",
            "'no <script src> tags'",
            "'if (a <b && c > 1) d = 2'",
            // An element whose name starts with a capital has no other.
            "'<Image missing>'",
            "'<Li>'",
            "'<Button size=1>Save</Button>'",
            // What such a tag holds runs to its end tag, and there is none.
            "'<script> tags are not allowed'",
            "'<title>'",
            // No element has the name.
            "'<key>Name</key>'",
            "'<-- a=b'",
            // The tags are in an address.
            "'data:image/svg+xml,<svg xmlns=\"a\"></svg>'",
            "'url(\"data:image/svg+xml;utf8,<svg xmlns=1></svg>\")'",
            "'data:text/html,<p>Hi</p>'",
            "'data:application/xhtml+xml,<p>Hi</p>'",
            // Neither side writes one.
            "`${a ? '<' : 'li>'}`",
            "`Ada <${email}>`",
            // A value is less than another.
            "`<${least} min (n=${count})`",
            "`Slow <${least}ms, p95=${most}ms`",
            "`<${least} min (n=${count}) -> ok`",
            "`size<${most} AND kind='a' AND size>${least}`",
            "`size(a)<${most} AND kind='a' AND b>1`",
            "`sizes[0]<${most} AND kind='a' AND b>1`",
            "`<${least} n=1 <b`",
            "'<name>'",
            "'<ada-l@example.com>'",
            "'</ada-l@example.com>'",
            "'<- Back'",
            "'<3'",
            "'<!-- note -->'",
            "'&lt;b&gt;'",
            // No element has a `<` in its name.
            "'<div<x y'",
            "'a<br<b'",
            "'a</b<c'",
        ] {
            assert!(!is_markup(source), "{source}");
        }
    }

    #[test]
    fn many_signs_that_start_no_tag_are_read_at_once() {
        // Looked at to the end, or from the start, for each one, they would
        // take minutes.
        for text in [
            "<".repeat(400_000),
            "<${a} ".repeat(100_000),
            "<a ".repeat(200_000),
            format!("{}<${{a}}>{}", " ".repeat(200_000), "<ul>".repeat(100_000)),
        ] {
            let started = std::time::Instant::now();
            assert!(!with_written(&format!("`{text}`"), |written| {
                written.is_some_and(WrittenMarkup::is_markup)
            }));
            assert!(started.elapsed() < std::time::Duration::from_secs(20));
        }
    }

    #[test]
    fn a_long_markup_with_many_sides_is_read_at_once() {
        // Read once for each side, it would take minutes.
        let sides: Vec<String> = (0..64)
            .map(|side| format!("a === {side} ? 'S{side}' : "))
            .collect();
        let text = "a < b x < y ".repeat(80_000);
        let source = format!("`<p>{text}</p><b>${{{}''}}</b>`", sides.concat());
        let started = std::time::Instant::now();
        assert_eq!(seen(&source).len(), 65);
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }

    #[test]
    fn many_attributes_of_an_element_are_read_at_once() {
        // Compared with each other, they would take minutes.
        for source in [
            format!("'<input {}>'", "value=a ".repeat(100_000)),
            format!("'<meta {}>'", "content=a ".repeat(100_000)),
        ] {
            let started = std::time::Instant::now();
            assert!(seen(&source).is_empty());
            assert!(started.elapsed() < std::time::Duration::from_secs(20));
        }
    }

    #[test]
    fn many_texts_after_white_space_are_read_at_once() {
        // The white space looked at again for each, they would take minutes.
        let space = " ".repeat(200_000);
        let source = format!("'{space}{}{space}'", "<b>a</b>".repeat(50_000));
        let started = std::time::Instant::now();
        assert_eq!(seen(&source).len(), 50_000);
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }

    #[test]
    fn a_long_sum_is_read_at_once() {
        // Read again for each operand, 40,000 of them would take minutes.
        let source = format!("'<ul>'{}", " + '<li>One</li>' + a".repeat(20_000));
        let started = std::time::Instant::now();
        assert_eq!(seen(&source).len(), 40_000);
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }

    #[test]
    fn conditions_in_one_another_are_read_at_once() {
        // Each text looked for in each of the conditions it is in, they would
        // take minutes. So many need more of the stack than a test has.
        let find = || {
            let source = format!(
                "'<p>First</p>'{}{}",
                " + (a ? '<p>One</p>'".repeat(1000),
                " : '<p>Two</p>')".repeat(1000)
            );
            let started = std::time::Instant::now();
            assert_eq!(seen(&source).len(), 2001);
            assert!(started.elapsed() < std::time::Duration::from_secs(20));
        };
        let thread = std::thread::Builder::new().stack_size(1 << 28);
        thread.spawn(find).unwrap().join().unwrap();
    }

    #[test]
    fn many_elements_in_a_line_are_read_without_comparing_each_with_each() {
        let source = format!("`{}`", "<b>One</b> ".repeat(100_000));
        let started = std::time::Instant::now();
        assert_eq!(seen(&source).len(), 100_000);
        let nested = format!("`{}`", "<b>One ".repeat(100_000));
        assert_eq!(seen(&nested).len(), 1);
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }
}
