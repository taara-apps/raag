datadir = get_option('datadir')
data_conf = configuration_data({'APP_ID': app_id})

desktop_file = configure_file(
  input: base_id + '.desktop.in',
  output: app_id + '.desktop',
  configuration: data_conf,
  install_dir: datadir / 'applications',
)
metainfo_file = configure_file(
  input: base_id + '.metainfo.xml.in',
  output: app_id + '.metainfo.xml',
  configuration: data_conf,
  install_dir: datadir / 'metainfo',
)
install_data(base_id + '.gschema.xml', install_dir: datadir / 'glib-2.0' / 'schemas')

# GNOME Shell search (src/shell_search.rs): where the provider is, and how
# the Shell starts Raag to answer when it isn't running.
search_conf = configuration_data({
  'APP_ID': app_id,
  'BINDIR': get_option('prefix') / get_option('bindir'),
})
configure_file(
  input: base_id + '.search-provider.ini.in',
  output: app_id + '.search-provider.ini',
  configuration: search_conf,
  install_dir: datadir / 'gnome-shell' / 'search-providers',
)
configure_file(
  input: base_id + '.service.in',
  output: app_id + '.service',
  configuration: search_conf,
  install_dir: datadir / 'dbus-1' / 'services',
)

icons = 'icons' / 'hicolor'
# Development builds wear construction stripes, to tell them from a release.
install_data(
  icons / 'scalable' / 'apps' / (app_id + '.svg'),
  install_dir: datadir / icons / 'scalable' / 'apps',
  rename: app_id + '.svg',
)
install_data(
  icons / 'symbolic' / 'apps' / (base_id + '-symbolic.svg'),
  install_dir: datadir / icons / 'symbolic' / 'apps',
  rename: app_id + '-symbolic.svg',
)

# meson test also checks the data files.
desktop_file_validate = find_program('desktop-file-validate', required: false)
if desktop_file_validate.found()
  test('validate-desktop', desktop_file_validate, args: [desktop_file])
endif

appstreamcli = find_program('appstreamcli', required: false)
if appstreamcli.found()
  test('validate-metainfo', appstreamcli, args: ['validate', '--no-net', '--explain', metainfo_file])
endif

glib_compile_schemas = find_program('glib-compile-schemas')
test(
  'validate-schema',
  glib_compile_schemas,
  args: ['--strict', '--dry-run', meson.current_source_dir()],
)
