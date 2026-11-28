# russl

russl (pronounced *Russel*) is the Rust Shader Language. You write shaders (programs that run on
the GPU) in Rust syntax, and they compile when you build your crate. The GPU code reads like the
rest of the crate, and no shader compiler runs on the machines of the people who use your program.

Rust and WGSL (the shader language of WebGPU) already share most of their syntax. russl uses a
macro and a compiler to close the gap. The compiler parses the source with `syn`, type-checks it and
converts it into a [naga](https://github.com/gfx-rs/wgpu/tree/trunk/naga) module. It then
validates the module and emits the results as constants.

russl has its own front end (the part that reads and checks the source). It interns identifiers,
which means that it stores each name once. It keeps types in a hash-consed arena, a store with one
copy of each distinct type. An analyzer gives every expression a type, with the abstract literals of
WGSL. It checks places (values that you can assign to), mutability and resource bindings. It also
checks the inputs and outputs of entry points (the functions that the GPU starts). It warns about
Rust naming conventions and unused bindings.

The compiler converts the checked module directly into the intermediate representation (IR) of naga.
An error points at the token in your source that caused it. The `russl` command line tool shows the
error with a snippet of that source.

Modules import each other with `use`, inside a crate and across crates. A module without entry
points is a library, and its `pub` items are its interface. A shader contains only what its entry
points reach.

The compiler fixes the value of a `#[pipeline]` constant at build time, never at run time. This is
called specialization. A module that holds `#![specialize(path::to::shader)]` and
`const NAME: T = value;` items expands to the artifacts (compiled outputs) of that shader, with
those values.

### Conditional source

`#if`, `#elif`, `#else` and `#endif` choose source by the pipeline constants of the program. They
apply before the compiler parses the source. A condition can therefore choose an item, a binding, a
struct field, a parameter of an entry point or a statement. A library module sees the value that
its shader is specialized with. For example, you can build one file for a device with storage
buffers and for a device without them:

```rust
#[pipeline] const TIER: u32 = 0;

#if TIER == 2
    #[group(0)] #[binding(1)] pub static DATA: Texture2D<f32>;
    pub fn load(i: u32) -> Vec4 { DATA.load(IVec2::new(i as i32, 0), 0) }
#else
    #[group(0)] #[binding(1)] pub static DATA: Storage<[Vec4]>;
    pub fn load(i: u32) -> Vec4 { DATA[i] }
#endif
```

A condition is a bool or a comparison of numbers (`==`, `!=`, `<`, `<=`, `>`, `>=`). You can combine
conditions with `!`, `&&`, `||` and brackets. Each variant is a separate specialization
(`#![specialize(..)]` with `const TIER: u32 = 2;`) with its own set of artifacts. The compiler
builds each variant at compile time, and a program picks one at run time. A condition must name a
constant that you declare outside every conditional.

## Usage

```toml
[dependencies]
russl = "0.3"
```

A `russl!` block is one shader module. A module with entry points expands to the constants `WGSL`,
`MSL`, `HLSL`, `SPIRV` and `GLSL`. A module without entry points is a library that other modules
`use`.

```rust
mod sdf {
    russl::russl! {
        /// The distance from `p` to a box of half-size `b` with corner radius `r`.
        pub fn rounded_box(p: Vec2, b: Vec2, r: f32) -> f32 {
            let q = p.abs() - b + r;
            q.max(Vec2::ZERO).length() + q.x.max(q.y).min(0.0) - r
        }
    }
}

mod card {
    russl::russl! {
        use super::sdf::rounded_box;

        struct Card { size: Vec2, radius: f32, color: Vec4 }

        struct VsOut {
            #[builtin(position)] pos: Vec4,
            #[location(0)] local: Vec2,
        }

        #[group(0)] #[binding(0)] static CARD: Uniform<Card>;
        #[pipeline] const SOFT_EDGE: bool = true;

        const CORNERS: [Vec2; 6] = [
            Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(1.0, 1.0),
            Vec2::new(-1.0, -1.0), Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0),
        ];

        #[vertex]
        fn vs(#[builtin(vertex_index)] vi: u32) -> VsOut {
            let corner = CORNERS[vi];
            VsOut { pos: Vec4::new(corner, 0.0, 1.0), local: corner * CARD.size * 0.5 }
        }

        #[fragment]
        #[location(0)]
        fn fs(input: VsOut) -> Vec4 {
            let d = rounded_box(input.local, CARD.size * 0.5, CARD.radius);
            if d > 1.0 {
                discard!();
            }
            let aa = if SOFT_EDGE { d.fwidth() } else { 0.0001 };
            let alpha = 1.0 - d.smoothstep(-aa, aa);
            CARD.color * alpha
        }
    }
}

mod card_hard {
    russl::russl! {
        #![specialize(super::card)]
        const SOFT_EDGE: bool = false;
    }
}
```

You can give `card::WGSL` to wgpu or WebGPU as it is. In the same way, `card::MSL` goes to Metal,
`card::SPIRV` goes to Vulkan, and so on. `card_hard` is the same shader with `SOFT_EDGE` fixed to
`false`.

rustc reports a mistake at the token that caused it. If you build a `Vec4` from a `Vec2` and one
float, you get this error:

```text
error: `Vec4::new` needs 4 components, found 3
 --> src/card.rs:7:13
  |
7 |             Vec4::new(local, d)
  |             ^^^^
```

### The host side

Each module also expands to what the host (your Rust program) needs to feed it. A struct gets a
Rust twin (a matching Rust type) that holds the same bytes as the buffer, with the offsets and
padding of WGSL. The twin has `Scene::new(..)`, `Scene::zeroed()`, `scene.as_bytes()`,
`Scene::SIZE` and `Scene::TINT_OFFSET`. When your crate builds, an assertion checks this layout.

Vectors are arrays. `Vec3` is `[f32; 3]`, but inside an array it is `[f32; 4]`, to match its
stride. Several shaders can share a struct from one library module, and they all use the twin of
that module. `#![bytemuck]` adds `bytemuck::Pod`.

The host also gets these constants:

- `SCENE_GROUP`, `SCENE_BINDING` and `SCENE_SIZE` for a binding
- `CONSTANTS` for the pipeline constants as built, in the `(name, f64)` list form of wgpu
- `VS_INPUTS` for the inputs of a vertex entry point, as (name, location, `wgpu::VertexFormat`
  variant)

### Shader files

You can also put shaders in `.russl` files. `russl_build` compiles them from `build.rs`, or the
`russl` command checks them. A directory is a module tree with the same layout as Rust modules. For
example, `shaders/shapes/ring.russl` (or `shaders/shapes/ring/mod.russl`) is
`crate::shapes::ring`. A file imports other files with `use crate::...`, `use super::...` or
`use self::...`.

```rust
// build.rs
fn main() {
    let card = russl_build::compile("shaders/card.russl").unwrap_or_else(|e| panic!("{e}"));
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    std::fs::write(out.join("card.wgsl"), &card.wgsl).unwrap();
}
```

```sh
russl check shaders/card.russl --deny-warnings   # what CI runs
russl emit shaders/card.russl msl                # or wgsl, hlsl, glsl, spirv
```

Each release has archives of the `russl` command for macOS, Linux and Windows. To build the command
from source, run `cargo install russl_cli`.

### Extensions

A framework can add to russl through `russl_compiler::Extension`, without a change to russl itself.
An extension can add these things:

- A prelude: a library module whose public items every shader module of the framework sees.
- Extern functions. A shader declares `extern { fn aux(i: u32) -> Vec4; }`, and the extension
  defines the function. One shader can then link against a different implementation for each
  backend or tier.
- Builtins that the extension converts to naga on its own, for what russl source cannot express.
- Rules for the checked program: its bindings, entry points and pipeline constants.

The shader macro of a framework is `russl_expand` with that extension. The code is two functions
long:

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
program compiles with the extension of its root. `russl_build::compile_ext` also takes an
extension.

### WGSL from another front end

A shader language with its own front end can use russl for every target other than WGSL.
`russl_compiler::compile_wgsl(source, constants)` takes one WGSL module, with a vertex and a
fragment entry point, or with a compute entry point. It returns the same `Artifacts`: MSL, HLSL,
SPIR-V and GLSL ES. Reflection is data that describes the compiled shader, and `reflection.native`
gives the slots of each target.

The key of a pipeline constant is the `@id` of its override (a WGSL constant that the caller can
set), written as a number. Without an `@id`, the key is the name of the override. These cases are
errors:

- An unknown key
- A key that you give twice
- A value that the type of the override cannot hold

Some reflection comes from the checks that russl does itself, such as struct twins and vertex
inputs. Those parts are empty for a WGSL module. naga reports the errors for this function against
the WGSL source. Validation allows every naga capability. If your front end targets only WebGPU, it
must itself reject the features that WebGPU does not have.

For each entry point, russl numbers the Metal slots over every binding in the module. As a result,
a layout that you build for that module makes every binding visible to every stage.

The slots in `reflection.native` follow the models that `native.rs` documents, for russl source and
for WGSL. A minor version keeps this slot numbering. A release that changes it is a breaking
release.

## Toy

`russl-toy` is a live shader playground built with the
[Blinc](https://github.com/project-blinc/Blinc) UI framework. You write russl and watch it draw. A
sketch is the shader program that you edit. Its modules are tabs in the editor, beside the live
preview. In the inspector, you set the pipeline constants and see what the shader binds. The panel
under the editor and the preview holds the problems, the output for each target and a console.

![russl-toy showing the inspector, the editor, the live preview, the GLSL ES output and the console](toy/screenshot.png)

Each release has archives of `russl-toy` for macOS on Apple Silicon, Linux x86_64 and Windows. To
build it from source and start it, use this command:

```sh
cd toy && cargo run --release
```

## Design

- The syntax is Rust, with `fn`, `struct`, `const`, `let`, `if`/`else`, `match` and `for` over
  ranges. Builtins are method calls (`v.dot(w)`, `x.clamp(a, b)`, `x.fwidth()`). Texture methods
  include `atlas.sample_level(sampler, uv, 0.0)`, `t.load(coord, 0)` and `t.dimensions()`. A depth
  texture with a comparison sampler has `map.sample_compare(sampler, uv, depth)`. You also get
  `discard!()` and swizzles (vector parts chosen by name) on both sides of `=` (`c.xz = v`).
  Constants can set the size of an array (`[f32; TAPS * 2]`), and arrays can be repeated
  (`[0.0; N]`). `f16`, `HVec*`, and Rust operators and casts work too.
- Generics work, as in `fn lerp<T: Float>(..)`, `fn blur<const N: u32>(w: [f32; N])`,
  `struct Pair<T>` and `struct Ring<const N: u32>`. The compiler builds each one once for each
  distinct set of arguments. A call can infer the arguments (through `Pair<T>` too), or it can name
  them: `zeros::<4>()`, `Pair::<Vec2> { .. }`. The bounds are `Float`, `Int`, `Numeric`, `Scalar`
  and `Vector`.
- russl applies the rules of WGSL to your Rust source. It checks entry-point inputs and outputs,
  bindings, and the uniform buffer layout (16-byte array strides and struct alignment). These
  checks run before naga sees the module, and an error points at the field that causes it.
- Every compile produces every target at build time, through the backends of naga. The targets are
  WGSL for WebGPU, MSL for Metal, HLSL for Direct3D 12, SPIR-V for Vulkan and GLSL ES for WebGL2.
  A platform takes the artifact that it needs, and it never compiles a shader at run time. MSL
  targets version 2.1. A shader has no GLSL if it needs something that WebGL2 does not have, such
  as storage buffers.
- Each target has its native binding model. MSL binds resources as the Metal backend of wgpu does,
  so the passthrough shader modules of wgpu take it as it is. HLSL uses register = binding and
  space = group. SPIR-V uses set = group. `Artifacts::reflection.native` lists the slots of each
  target. CI checks every target with the compiler for that target (spirv-val, DXC, the Metal
  compiler, glslang).
- You can reuse modules. A module without entry points is a library. `use` imports its `pub`
  functions, types and bindings by path, across files and crates. The compiler emits only what an
  entry point reaches. If other crates import a module, that module and every module that it imports
  must start with `#![export]`. Any other module stays inside its Rust module. You can therefore
  include one file under several Rust modules (`#[path]`), and each one compiles against the imports
  beside it. The export, import and linking of HXSL, from Heaps, inspired this design.
- An error points at your token, never at a line number in generated WGSL.
- A framework can add its own prelude, extern functions, builtins and rules without a change to the
  core.

russl does not aim to compile arbitrary Rust (for that, see
[rust-gpu](https://github.com/Rust-GPU/rust-gpu)), to compile at run time, or to offer features
that WGSL cannot express.

`fixtures/blinc_sdf` is the SDF (signed distance field) core shader of Blinc, written in russl. Its
simple pipeline is a specialization of that shader. Blinc compares that pipeline with its own,
pixel for pixel.

## Crates

| crate | role |
|---|---|
| `russl` | the facade: re-exports the macro and the small runtime types |
| `russl_compiler` | the compiler that everything else shares, with no GPU dependency |
| `russl_macros` | the `russl!` proc macro |
| `russl_expand` | the expansion behind `russl!`, which a framework uses for its own macro and extension |
| `russl_build` | compiles shader files, and what they import, from `build.rs` |
| `russl_cli` | `russl check` and `russl emit` on shader files, for CI and to read the output |

russl pins naga to the version that wgpu uses in [Blinc](https://github.com/project-blinc/Blinc).
The pin moves when that version moves.

## Tracking

Plans, bugs and work in progress are in [git-bug](https://github.com/git-bug/git-bug), inside the
repository (`refs/bugs/*`). To fetch and list the issues, run these commands:

```sh
git-bug pull bugs   # fetch the issues
git-bug bug         # list them
```

## License

Apache-2.0, see [LICENSE](LICENSE).
