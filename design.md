# Design of russl

This document explains how russl works and why. The [README](README.md) shows how to use it.

## Goals

russl has these goals:

- You write shaders in Rust syntax, inside a Rust crate.
- When you build the crate, russl compiles every shader. The program does not compile a shader at
  run time.
- An error points at the token in your source that caused it.
- One source gives an artifact (a compiled output) for each target.
- A framework can add to the language without a change to russl.

russl does not compile arbitrary Rust. For that, see
[rust-gpu](https://github.com/Rust-GPU/rust-gpu). A framework can add builtins through an
[extension](#extensions). Without one, russl offers only what WGSL (the shader language of WebGPU)
can express.

## The language

The syntax is Rust, with `fn`, `struct`, `const`, `let`, `if`/`else`, `match`, `while`, `loop` and
`for` over ranges. Rust operators and casts work. The [README](README.md#usage) shows entry points
and resource bindings.

- Builtins are method calls: `v.dot(w)`, `x.clamp(a, b)`, `x.fwidth()`.
- Texture methods include `atlas.sample_level(sampler, uv, 0.0)`, `t.load(coord, 0)` and
  `t.dimensions()`. A depth texture with a comparison sampler has
  `map.sample_compare(sampler, uv, depth)`.
- Swizzles (vector parts chosen by name) work on both sides of `=`: `c.xz = v`.
- A constant can set the size of an array (`[f32; TAPS * 2]`), and an array can repeat a value
  (`[0.0; N]`).
- `discard!()` and `f16` are available, with the vectors `HVec2`, `HVec3` and `HVec4` of `f16`.

## The compile pipeline

A shader program is one module and the modules that it imports. The compiler runs these steps in order:

1. It reads the pipeline constants and chooses the conditional source (`#if`) in each module.
2. It links each `extern` function to the definition from the [extension](#extensions), and adds the
   prelude of the extension. Without an extension, there is no prelude.
3. It parses each module with `syn`.
4. Its front end (the part that resolves names and types) turns the syntax into an intermediate
   form.
5. Its analyzer gives every expression a type and applies the rules.
6. The extension applies its own rules.
7. It takes the value of each pipeline constant.
8. It converts the program into a [naga](https://github.com/gfx-rs/wgpu/tree/trunk/naga) module,
   and naga validates the module.
9. It fixes each constant at its value, validates the module again, and the naga backends write each
   target.
10. The macro emits the artifacts and the Rust items that the host (your Rust program) needs.

If a step finds an error, the compiler stops before the next step and reports the errors that it
found. A library module (a module without entry points) skips steps 8 and 9, because it has no
target output. It still gets its Rust items.

## The front end

russl parses with `syn` and has its own front end after that. This gives better errors, because the
rules of WGSL apply to your Rust tokens, and an error points at a token. A compiler that first
writes WGSL text reports errors against that text.

The front end stores each name and each distinct type once, so it can compare them as numbers.

Names at module scope resolve before function bodies, so items can refer to each other in any order.
Local names resolve through block scopes. A second `let` with the same name makes a new local, as in
Rust.

## The analyzer

The analyzer gives every expression a type. A literal without a suffix has an abstract type until
the code around it gives it a type, as in WGSL. The analyzer also applies rules to these things:

- Places (values that you can assign to) and mutability.
- The inputs and outputs of entry points (the functions that the GPU starts).
- Resource bindings.
- The layout of uniform buffers and [immediate data](#immediate-data). Array elements are 16 bytes
  apart. A member whose type is a struct starts on a 16-byte boundary. An error points at the field
  that breaks a rule.
- Recursion, which no target supports.

It warns about Rust naming conventions and unused items.

The analyzer records which functions call which. It orders the functions with callees before
callers. The compiler emits only the functions and bindings that an entry point of the root module
(the module that you compile) reaches.

## Generics

Functions and structs can be generic, as in `fn lerp<T: Float>(..)`,
`fn blur<const N: u32>(w: [f32; N])`, `struct Pair<T>` and `struct Ring<const N: u32>`. A generic
item is a template. For each distinct set of arguments, the compiler builds one instance, with the
type and constant parameters bound. The analyzer infers the arguments at each call, also through a
generic struct such as `Pair<T>`. A call or a struct value can also name them, as in
`zeros::<4>()` for `fn zeros<const N: u32>()` and `Pair::<Vec2> { .. }`.

The bounds `Float`, `Int` and `Numeric` accept scalars and vectors of those numbers. `Scalar`
accepts any scalar, and `Vector` accepts any vector. An error inside an instance names
the instance. A template with more than 64 instances is an error, because such a template usually
builds new instances of itself without end.

## Modules and imports

A module imports another module with `use`, inside a crate or across crates. A library module offers
its `pub` items to importers.

### Imports in a macro

A procedural macro sees only its own tokens, so it cannot read another module. russl moves source
between modules with callbacks. The macro carries the modules that it loaded in the tokens that it
passes from one call to the next:

1. Each expansion defines a macro named `russl_module` in its Rust module. This macro gives the
   source of the module to another macro, called the continuation.
2. For `use crate::sdf::common::f;`, the expansion calls `crate::sdf::common::russl_module!`.
3. That macro calls the continuation with the source attached.
4. The continuation queues the imports of the new module.
5. When it holds every module of the shader program, it compiles them.

Each expansion also re-exports every module that it loaded, under hidden names. An importer can
therefore reach a dependency of a dependency without the path of that module.

An import inside any branch of a [conditional](#conditional-source) counts as an import. The
compiler chooses the branch after it holds all the modules.

### Export rules

If other crates import a module, that module and every module that it imports must start with
`#![export]`. russl then puts a hidden macro for the module at the root of its crate. The name of
this macro comes from the source text and its position, so one crate cannot export the same file
twice. A module without `#![export]` stays inside its Rust module. You can include one such file
under several Rust modules (with `#[path]`). Each copy compiles against the modules that its `use`
paths reach from there.

The export, import and linking of HXSL, the shader language of the Heaps engine, inspired this
design.

### Shader files

`russl_build` and the `russl` command read `.russl` files instead of macro input. The directory of
the root file (or one that you name) is the root of a module tree with the same layout as Rust
modules. russl follows the `use` items from the root file and reads each file once. When one of these files changes, Cargo runs your build script
again.

## Pipeline constants and specialization

A `#[pipeline]` constant has a value that the compiler fixes at build time. To give it another
value, you write a second module with `#![specialize(path::to::shader)]` and
`const NAME: T = value;` items:

```rust
mod card_hard {
    russl::russl! {
        #![specialize(super::card)]
        const SOFT_EDGE: bool = false;
    }
}
```

This module expands to the artifacts of `card` with that value. This is called specialization. The
compiler compiles `card` as the root of the program. Only a module with entry points can be
specialized.

The naga backends do not accept pipeline constants, so russl fixes each constant at its value
before they write.

## Conditional source

`#if`, `#elif`, `#else` and `#endif` choose source by the pipeline constants of the program. They
work on tokens, before the parser. A condition can therefore choose an item, a binding, a struct
field, a parameter of an entry point or a statement.

For example, one file can serve a device with storage buffers and a device without them:

```rust
#[pipeline] const TIER: u32 = 0;

// Tier 2 stands for a device without storage buffers.
#if TIER == 2
    #[group(0)] #[binding(1)] pub static DATA: Texture2D<f32>;
    pub fn load(i: u32) -> Vec4 { DATA.load(IVec2::new(i as i32, 0), 0) }
#else
    #[group(0)] #[binding(1)] pub static DATA: Storage<[Vec4]>;
    pub fn load(i: u32) -> Vec4 { DATA[i] }
#endif
```

A condition is a bool or a comparison of numbers (`==`, `!=`, `<`, `<=`, `>`, `>=`). You can combine
conditions with `!`, `&&`, `||` and brackets. Declare each constant that a condition names outside
all conditionals. A library module sees the same values as the shader that imports it.

Each variant is a separate specialization (`#![specialize(..)]` with `const TIER: u32 = 2;`) with
its own artifacts. The compiler builds each variant
at compile time, and the program picks one at run time.

## Immediate data

Immediate data is a small block of settings that the host sends with each draw or dispatch, without
a buffer. naga 26 and wgpu 26 call it a push constant. You declare it without a group or a binding:

```rust
struct Draw { offset: Vec2, scale: f32 }
static DRAW: Immediate<Draw>;
```

These rules apply:

- The type is a struct, with the layout of a uniform buffer.
- A shader program has one immediate at most.
- The shader cannot write to it.

The host gets the twin of the struct and the constant `DRAW_SIZE`. In wgpu 26, the device needs the
`PUSH_CONSTANTS` feature. The pipeline layout needs one push constant range from 0 to `DRAW_SIZE`
that is visible to every stage of the module.

A browser with WebGPU does not accept the WGSL of such a module, which says `var<push_constant>`. On
OpenGL and WebGL2, wgpu sets the values as plain uniforms, and it offers 256 bytes.

## Conversion to naga

The compiler converts the analyzed program directly into the intermediate representation (IR) of
naga. There is no WGSL text between the two. Each item in the naga module records its place in your
source. If naga rejects the module, russl points at that place.

## Targets

A compile of a module with entry points writes all the targets:

| target | used by | notes |
|---|---|---|
| WGSL | WebGPU and wgpu | |
| MSL | Metal | version 2.1, for macOS 10.14 and iOS 12 or later |
| HLSL | Direct3D 12 | shader model 5.1 |
| SPIR-V | Vulkan | version 1.0 |
| GLSL ES 3.00 | WebGL2 | one source for each vertex or fragment entry point |

A platform takes the artifact that it needs. Each artifact is a constant, so a program that does not
read a constant does not keep it in the binary.

WebGL2 does not have compute shaders, storage buffers or `f16`. A compute entry point gets no GLSL
source. A module that needs storage buffers or `f16` has no GLSL at all, and
`Artifacts::glsl_missing` gives the reason.

russl changes the SPIR-V of naga in one way. It removes layout decorations from types that no buffer
uses, because Vulkan does not allow them there.

CI compiles the outputs of its test shaders with spirv-val, DXC, the Metal compiler and glslang.

### Native bindings

Each target numbers resources in its own way:

- MSL uses the assignment of the Metal backend in wgpu, for a layout with every binding of the
  module visible to every stage. An immediate takes buffer 0 of every stage, and the other buffers
  start at 1. wgpu 26 loads this MSL through a passthrough shader module in compute pipelines only.
- HLSL uses register = binding and space = group. Samplers go through the sampler heap of naga. An
  immediate is at `b0, space254`.
- SPIR-V uses descriptor set = group and binding = binding. An immediate is the push constant block.
- GLSL ES combines textures with samplers. `reflection.native` gives the names to bind. An immediate
  becomes plain uniforms, which `reflection.native` lists with their byte offsets.

The compiler returns an `Artifacts` value, and its `reflection` field holds data that describes the
compiled shader. `reflection.native` lists the slots of each target. These numbers are a contract:
only a breaking release changes them. The comments in `native.rs` of `russl_compiler` define them.

## The host side

Each module also expands to Rust items for the host:

- A twin (a matching Rust type) for each struct. The twin is `#[repr(C)]` with explicit padding, so
  its bytes are the bytes of the GPU buffer. For a struct `Card`, it has `Card::new(..)`,
  `Card::zeroed()`, `card.as_bytes()`, `Card::SIZE` and an offset for each field, such as
  `Card::COLOR_OFFSET`. The build asserts its size and offsets.
- `CARD_GROUP`, `CARD_BINDING` and `CARD_SIZE` for a binding named `CARD`.
- `DRAW_SIZE` for [immediate data](#immediate-data) named `DRAW`.
- `CONSTANTS`, the pipeline constants as built, in the `(name, f64)` list form of wgpu.
- `VS_INPUTS` for the inputs of a vertex entry point named `vs`, as (name, location, name of the
  `wgpu::VertexFormat` variant).

Vectors are arrays. `Vec3` is `[f32; 3]`, but an array element of type `Vec3` is `[f32; 4]`, to
match its stride. Matrix columns have the same padding, and `f16` is stored as `u16` bits.

Several shaders can import one struct from a library module, and they all use the twin of that
module. `#![bytemuck]` adds `bytemuck::Pod` and `Zeroable`.

## Diagnostics

In the macro, an error is a `rustc` error at the token that caused it. A stable procedural macro
cannot emit a warning. For each warning, russl therefore emits a use of a deprecated item at that
token. `rustc` shows the message as a deprecation warning, so `allow(deprecated)` hides it.

The `russl` command and `russl_build` show each error with a snippet of the source file. The command
option `--deny-warnings` makes every warning a failure.

## Extensions

A framework implements `russl_compiler::Extension` to add to the language:

- A prelude: a library module whose public items every module of a program sees. The items of a
  module shadow them.
- Extern functions. A shader declares `extern { fn aux(i: u32) -> Vec4; }`, and the extension
  supplies the definition. The signature of the definition must match the declaration. One shader
  can then link against a different implementation for each backend or tier.
- Builtins that the extension converts to naga itself, for what russl source cannot express.
- Rules over the analyzed program: its bindings, immediate data, entry points and constants.

The shader macro of a framework is `russl_expand` with that extension. A procedural macro crate
(here `my_macros`) holds this code, where `MyExtension` is the type of the framework:

```rust
#[proc_macro]
pub fn my_shader(input: TokenStream) -> TokenStream {
    expander().expand(input.into()).into()
}

#[doc(hidden)]
#[proc_macro]
pub fn __my_continue(input: TokenStream) -> TokenStream {
    expander().resume(input.into()).into()
}

fn expander() -> russl_expand::Expander<'static> {
    russl_expand::Expander {
        continuation: quote::quote! { ::my_macros::__my_continue },
        extension: &MyExtension,
    }
}
```

Modules that use `russl!` and modules that use the macro of a framework can import each other. A
program compiles with the extension of its root module. `russl_build::compile_ext` also takes an
extension.

## WGSL from another front end

A shader language with its own front end can use russl to write the other targets.
`russl_compiler::compile_wgsl(source, constants)` takes one WGSL module with entry points. It
validates the module and returns the same `Artifacts` type that a russl module gives. `constants` is
a list of `(&str, f64)` pairs. Each pair sets an override (a WGSL constant that the caller can set).

The key of an override with an `@id` is that number as a string, such as `"3"`. Without an `@id`, the
key is the name of the override. These cases are errors:

- An unknown key.
- A key that you give twice.
- A value that the type of the override cannot hold.

The reflection that comes from russl source, such as struct twins and vertex inputs, is empty for
a WGSL module. `reflection.native` and `reflection.constants` are filled. naga reports errors against
the WGSL source.

For each entry point, russl numbers the Metal slots over every binding in the module. A layout
that you build for that module therefore makes every binding visible to every stage.

Validation allows every naga capability. A front end that targets only WebGPU must reject the
features that WebGPU does not have.

## Tests against a real shader

`fixtures/blinc_sdf` holds the SDF (signed distance field) core shader of
[Blinc](https://github.com/project-blinc/Blinc). It builds that shader twice: the full version, and a
simple one for plain shapes that is a specialization with the optional features off. Its tests make
sure that both versions build with their constants fixed.
