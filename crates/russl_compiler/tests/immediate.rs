//! Immediate data (push constants): the rules on its declaration, and where each target takes
//! it.

use russl_compiler::{
    Artifacts, HlslSlot, ImmediateLayout, MslSlot, Severity, compile, compile_wgsl,
};

/// An immediate read by both stages, beside a uniform, a texture and a sampler.
const SHADER: &str = include_str!("corpus/immediate.russl");

/// The byte offset of each member of `Draw`.
const OFFSETS: [u32; 8] = [0, 8, 12, 16, 32, 48, 80, 88];

fn shader() -> Artifacts {
    compile(SHADER.parse().unwrap()).unwrap_or_else(|d| panic!("{d:?}"))
}

/// The first error contains `text`, at `line` and `column` (both from 1).
fn error_at(src: &str, text: &str, line: usize, column: usize) {
    let d: Vec<_> = match compile(src.parse().expect("tokens")) {
        Ok(_) => panic!("expected errors"),
        Err(d) => d
            .into_iter()
            .filter(|d| d.severity == Severity::Error)
            .collect(),
    };
    let first = d.first().unwrap_or_else(|| panic!("no error"));
    let all: Vec<_> = d.iter().map(|d| d.to_string()).collect();
    assert!(first.message.contains(text), "message: {all:?}");
    let at = first.span.start();
    assert_eq!((at.line, at.column + 1), (line, column), "{all:?}");
}

#[test]
fn the_host_learns_its_name_and_size_and_it_is_not_a_binding() {
    let a = shader();
    assert_eq!(
        a.reflection.immediate,
        Some(ImmediateLayout {
            name: "DRAW".into(),
            size: 96
        })
    );
    assert!(a.reflection.bindings.iter().all(|b| b.name != "DRAW"));
    let draw = a
        .reflection
        .structs
        .iter()
        .find(|s| s.name == "Draw")
        .unwrap();
    let offsets: Vec<u32> = draw.fields.iter().map(|f| f.offset).collect();
    assert_eq!(offsets, OFFSETS);
}

#[test]
fn wgsl_declares_a_push_constant() {
    let a = shader();
    assert!(a.wgsl.contains("var<push_constant> DRAW"), "{}", a.wgsl);
}

#[test]
fn metal_gives_it_buffer_0_of_every_stage_and_counts_the_rest_after_it() {
    let a = shader();
    for entry in ["vs", "fs"] {
        let e = a
            .reflection
            .native
            .msl
            .iter()
            .find(|e| e.entry_point == entry)
            .unwrap();
        assert_eq!(e.immediate_buffer, Some(0), "{entry}");
        assert_eq!(e.resources[0].slot, MslSlot::Buffer(1), "{entry}");
    }
    let vs = &a.reflection.native.msl[0];
    assert_eq!(vs.sizes_buffer, Some(2));
    assert!(a.msl.contains("DRAW [[buffer(0)]]"), "{}", a.msl);
    assert!(a.msl.contains("VIEW [[buffer(1)]]"), "{}", a.msl);
}

#[test]
fn hlsl_declares_it_in_a_space_no_group_reaches() {
    let a = shader();
    assert_eq!(
        a.reflection.native.hlsl_immediate,
        Some(HlslSlot::Register {
            class: 'b',
            index: 0,
            space: 254
        })
    );
    assert!(
        a.hlsl.contains("DRAW: register(b0, space254)"),
        "{}",
        a.hlsl
    );
}

#[test]
fn spirv_has_a_push_constant_block_that_keeps_its_layout() {
    let w = shader().spirv;
    let (mut variable, mut pointees, mut offsets) = (None, Vec::new(), Vec::new());
    let mut members = Vec::new();
    let mut i = 5;
    while i < w.len() {
        let (count, op) = ((w[i] >> 16) as usize, w[i] & 0xffff);
        match op {
            // OpTypeStruct <id> <member type>..
            30 => members.push((w[i + 1], w[i + 2..i + count].to_vec())),
            // OpTypePointer <id> PushConstant <type>
            32 if w[i + 2] == 9 => pointees.push((w[i + 1], w[i + 3])),
            // OpVariable <pointer type> <id> PushConstant
            59 if w[i + 3] == 9 => variable = Some(w[i + 1]),
            // OpMemberDecorate <type> <member> Offset <n>
            72 if w[i + 3] == 35 => offsets.push((w[i + 1], w[i + 4])),
            _ => {}
        }
        i += count;
    }
    let variable = variable.expect("a push constant variable");
    let block = pointees.iter().find(|p| p.0 == variable).unwrap().1;
    // naga's block holds `Draw` as its one member.
    let draw = members.iter().find(|m| m.0 == block).unwrap().1[0];
    let of_draw: Vec<u32> = offsets
        .iter()
        .filter(|o| o.0 == draw)
        .map(|o| o.1)
        .collect();
    assert_eq!(of_draw, OFFSETS);
}

#[test]
fn glsl_names_the_uniforms_of_each_stage_with_their_offsets() {
    let a = shader();
    assert_eq!(a.glsl_missing, None);
    for g in &a.reflection.native.glsl {
        let source = &a
            .glsl
            .iter()
            .find(|s| s.entry_point == g.entry_point)
            .unwrap()
            .source;
        assert!(!g.immediates.is_empty(), "{}", g.entry_point);
        for (name, offset) in &g.immediates {
            let top = name.split(['.', '[']).next().unwrap();
            assert!(source.contains(top), "{top} in:\n{source}");
            assert!(*offset < 96, "{name} at {offset}");
        }
        let at = |end: &str| {
            g.immediates
                .iter()
                .find(|(n, _)| n.ends_with(end))
                .unwrap_or_else(|| panic!("{end} in {:?}", g.immediates))
                .1
        };
        assert_eq!(at(".offset"), 0);
        assert_eq!(at(".light.power"), 44);
        assert_eq!(at(".tints[1]"), 64);
    }
}

#[test]
fn a_module_without_one_keeps_its_slots() {
    let a = compile_wgsl(include_str!("corpus/bindings.wgsl"), &[]).unwrap();
    assert_eq!(a.reflection.native.hlsl_immediate, None);
    assert!(
        a.reflection
            .native
            .msl
            .iter()
            .all(|e| e.immediate_buffer.is_none())
    );
}

#[test]
fn wgsl_input_takes_the_same_slots() {
    let a = shader();
    let b = compile_wgsl(&a.wgsl, &[]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        a.reflection.native.hlsl_immediate,
        b.reflection.native.hlsl_immediate
    );
    assert!(b.msl.contains("[[buffer(0)]]"));
    assert_eq!(b.reflection.native.msl[1].immediate_buffer, Some(0));
}

#[test]
fn wgsl_input_with_two_is_refused() {
    let e = compile_wgsl(
        "struct A { x: f32 }
var<push_constant> a: A;
var<push_constant> b: A;
@vertex fn vs() -> @builtin(position) vec4<f32> { return vec4(a.x); }
@fragment fn fs() -> @location(0) vec4<f32> { return vec4(b.x); }",
        &[],
    )
    .unwrap_err();
    assert!(e.to_string().contains("one immediate at most"), "{e}");
}

#[test]
fn it_takes_no_group_or_binding() {
    error_at(
        r#"
struct S { x: f32 }
#[group(0)] #[binding(0)] static PUSH: Immediate<S>;
#[fragment] #[location(0)] fn fs() -> Vec4 { Vec4::splat(PUSH.x) }
"#,
        "takes no `#[group]`",
        3,
        34,
    );
}

#[test]
fn it_holds_a_struct() {
    error_at(
        r#"
static PUSH: Immediate<Vec4>;
#[fragment] #[location(0)] fn fs() -> Vec4 { PUSH }
"#,
        "takes a struct, not `Vec4`",
        2,
        1,
    );
}

#[test]
fn it_holds_nothing_the_host_cannot_send() {
    error_at(
        r#"
struct S { on: bool }
static PUSH: Immediate<S>;
#[fragment] #[location(0)] fn fs() -> Vec4 { if PUSH.on { Vec4::ONE } else { Vec4::ZERO } }
"#,
        "no `bool` in immediate data",
        3,
        1,
    );
    error_at(
        r#"
struct S { all: [Vec4] }
static PUSH: Immediate<S>;
#[fragment] #[location(0)] fn fs() -> Vec4 { PUSH.all[0] }
"#,
        "no runtime-sized array",
        3,
        1,
    );
}

#[test]
fn it_is_laid_out_as_a_uniform_buffer() {
    error_at(
        r#"
struct S { weights: [f32; 4] }
static PUSH: Immediate<S>;
#[fragment] #[location(0)] fn fs() -> Vec4 { Vec4::splat(PUSH.weights[0]) }
"#,
        "immediate data places array elements 16 bytes apart",
        2,
        12,
    );
}

#[test]
fn a_program_has_one() {
    error_at(
        r#"
struct S { x: f32 }
static FIRST: Immediate<S>;
static SECOND: Immediate<S>;
#[fragment] #[location(0)] fn fs() -> Vec4 { Vec4::splat(FIRST.x + SECOND.x) }
"#,
        "`FIRST` is already one",
        4,
        1,
    );
}

#[test]
fn it_is_read_only() {
    error_at(
        r#"
struct S { x: f32 }
static PUSH: Immediate<S>;
#[fragment] #[location(0)] fn fs() -> Vec4 { PUSH.x = 1.0; Vec4::ZERO }
"#,
        "`PUSH` is read-only",
        4,
        46,
    );
}
