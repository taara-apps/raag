project(
  'raag',
  version: '0.3.2',
  meson_version: '>= 1.0',
  license: 'GPL-3.0-or-later',
)

gnome = import('gnome')

base_id = 'io.github.taara_apps.Raag'
profile = get_option('profile')
if profile == 'development'
  app_id = base_id + '.Devel'
else
  app_id = base_id
endif

# Cargo.toml holds the version too; the two must agree.
cargo_version = run_command(
  'sed', '-n', 's/^version = "\\(.*\\)"$/\\1/p', files('Cargo.toml'),
  check: true,
).stdout().strip().split('\n')[0]
if cargo_version != meson.project_version()
  error('Cargo.toml says @0@ but meson.build says @1@'.format(cargo_version, meson.project_version()))
endif

subdir('data')
subdir('src')

gnome.post_install(
  glib_compile_schemas: true,
  gtk_update_icon_cache: true,
  update_desktop_database: true,
)
