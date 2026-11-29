# russl

russl (pronounced *Russel*) is the Rust Shader Language. You write shaders (programs that run on
the GPU) in Rust syntax. When you build your crate, russl translates them into WGSL, MSL, HLSL,
SPIR-V and GLSL ES. Your program ships these outputs and translates no shader at run time.

- An error points at the token in your source that caused it.
- Modules import each other with `use`, across files and crates.
- Generics, pipeline constants (values fixed at build time) and conditional source (`#if`) make the
  variants of a shader.
- Your host code (the Rust program that runs the shader) gets a matching struct for each shader
  struct.

The [design document](https://github.com/project-blinc/russl/blob/main/design.md) explains how
each feature works.

## Usage

```toml
[dependencies]
russl = "0.3"
```

A `russl!` block is one shader module. A module with entry points (the functions that the GPU
starts) expands to constants with its outputs. `WGSL`, `MSL` and `HLSL` are strings, and `SPIRV` is a
slice of words. `GLSL` holds an (entry point, source) pair for each vertex or fragment entry point
that WebGL2 can run. A module without entry points is a library that other modules `use`.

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

rustc reports a mistake at the token that caused it. For example, if a shader builds a `Vec4` from
a `Vec2` and one float, you get an error like this:

```text
error: `Vec4::new` needs 4 components, found 3
 --> src/card.rs:7:13
  |
7 |             Vec4::new(local, d)
  |             ^^^^
```

### The host side

Each module also expands to what your host code needs to feed the shader. A struct gets a twin (a
matching Rust type) that holds the same bytes as the GPU buffer. The twin of `Card` has
`Card::new(..)`, `card.as_bytes()` and `Card::SIZE`. With `#![bytemuck]` at the top of the module,
the twins also implement `bytemuck::Pod`, and your crate must depend on `bytemuck`. Your code also
gets constants for the bindings, the pipeline constants and the vertex inputs.

### Shader files

You can also put shaders in `.russl` files. A file holds the items of one module, as inside
`russl!`. The directory of the root file is the root of a module tree with the same layout as Rust
modules. For example, with the root in `shaders/`, the file `shaders/shapes/ring.russl` (or
`shaders/shapes/ring/mod.russl`) is `crate::shapes::ring`. A file imports other files with
`use crate::...`, `use super::...` or `use self::...`. `russl_build` compiles the files from
`build.rs`:

```toml
[build-dependencies]
russl_build = "0.3"
```

```rust
// build.rs
fn main() {
    let card = russl_build::compile("shaders/card.russl").unwrap_or_else(|e| panic!("{e}"));
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    std::fs::write(out.join("card.wgsl"), &card.wgsl).unwrap();
}
```

The `russl` command works on the same files. Each
[release](https://github.com/project-blinc/russl/releases) has archives of it for macOS, Linux and
Windows. To build it from source, run `cargo install russl_cli`.

```sh
russl check shaders/card.russl --deny-warnings   # fails on any warning
russl emit shaders/card.russl msl                # or wgsl, hlsl, glsl, spirv
```

### Extensions and other front ends

A framework can make its own shader macro that adds functions and rules to the language, with
`russl_compiler::Extension` (see
[Extensions](https://github.com/project-blinc/russl/blob/main/design.md#extensions)). A shader
compiler of its own can send WGSL to `russl_compiler::compile_wgsl` and get the other outputs (see
[WGSL from another front end](https://github.com/project-blinc/russl/blob/main/design.md#wgsl-from-another-front-end)).

## Toy

`russl-toy` is a live shader playground built with the
[Blinc](https://github.com/project-blinc/Blinc) UI framework. You write russl and watch it draw. The
toy contains the russl compiler, so it compiles your sketch (the shader program that you edit) while
you work. Its modules are tabs in the editor, beside the live preview. In the inspector panel, you
set the pipeline constants and see what the shader binds. The panel under the editor and the preview
holds the errors and warnings, the output for each target and a console.

![russl-toy showing the inspector, the editor, the live preview, the GLSL ES output and the console](https://raw.githubusercontent.com/project-blinc/russl/main/toy/screenshot.png)

Each [release](https://github.com/project-blinc/russl/releases) has archives of `russl-toy` for
macOS on Apple Silicon, Linux x86_64 and Windows. To build it from a clone of this repository and
start it, use this command:

```sh
cd toy && cargo run --release
```

## Crates

| crate | role |
|---|---|
| `russl` | the facade: re-exports the macro and the small runtime types |
| `russl_compiler` | the compiler that everything else shares, with no GPU dependency |
| `russl_macros` | the `russl!` proc macro |
| `russl_expand` | the expansion behind `russl!`, which a framework uses for its own macro and extension |
| `russl_build` | compiles shader files, and what they import, from `build.rs` |
| `russl_cli` | `russl check` and `russl emit` on shader files, for CI and to read the output |

russl writes its targets with [naga](https://github.com/gfx-rs/wgpu/tree/trunk/naga), the shader
library of wgpu. It pins naga to the version that wgpu uses in
[Blinc](https://github.com/project-blinc/Blinc), and the pin moves when that version moves.

## Tracking

Plans, bugs and work in progress are in [git-bug](https://github.com/git-bug/git-bug), inside the
repository (`refs/bugs/*`). To fetch and list the issues in a new clone, run these commands:

```sh
git-bug user new        # make an identity, which git-bug needs before it reads
git-bug pull origin     # fetch the issues
git-bug bug             # list them
```

## License

Apache-2.0, see [LICENSE](https://github.com/project-blinc/russl/blob/main/LICENSE).
