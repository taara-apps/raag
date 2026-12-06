# Cargo builds the program; Meson installs it with the rest of the app.
cargo = find_program('cargo')
# Tools build.rs runs: say so now, not from deep inside the build.
find_program('blueprint-compiler')
find_program('glib-compile-resources')
find_program('glib-compile-schemas')
# The app ID and profile are built into the program (see src/config.rs).
cargo_env = ['RAAG_APP_ID=' + app_id, 'RAAG_PROFILE=' + profile]

cargo_target_dir = meson.project_build_root() / 'cargo-target'
cargo_options = [
  '--manifest-path', meson.project_source_root() / 'Cargo.toml',
  '--target-dir', cargo_target_dir,
  '--locked',
]
if get_option('buildtype') == 'debug'
  rust_target = 'debug'
else
  cargo_options += ['--release']
  rust_target = 'release'
endif

custom_target(
  'cargo-build',
  build_by_default: true,
  build_always_stale: true,
  output: meson.project_name(),
  console: true,
  install: true,
  install_dir: get_option('bindir'),
  command: [
    'env', cargo_env, cargo, 'build', cargo_options,
    '&&', 'cp', cargo_target_dir / rust_target / meson.project_name(), '@OUTPUT@',
  ],
)

test(
  'cargo-test',
  cargo,
  args: ['test', cargo_options],
  env: cargo_env,
  timeout: 1200,
  is_parallel: false,
)
