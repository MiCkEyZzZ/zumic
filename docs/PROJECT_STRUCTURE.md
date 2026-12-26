# Repository Structure

```text
zumic
├── .agents/
│   ├── skills/
│   └── README.md
├── .cargo/
│   └── config.toml
├── .claude/
│   └── skills
├── .config/
│   ├── config.toml
│   └── nextest.toml
├── .github/
│   ├── ISSUE_TEMPLATE/
│   │   ├── bug_report.yml
│   │   ├── config.yml
│   │   ├── crash_report.yml
│   │   ├── enhancement.yml
│   │   ├── feature.yml
│   │   ├── other_stuff.md
│   │   └── question.yml
│   ├── actions/
│   │   ├── build-linux-artifacts/
│   │   │   └── action.yml
│   │   ├── build-macos-artifacts/
│   │   │   └── action.yml
│   │   ├── build-windows-artifacts/
│   │   │   └── action.yml
│   │   ├── build-zumic-binary/
│   │   │   └── action.yml
│   │   ├── fuzz/
│   │   │   └── action.yml
│   │   └── upload-artifacts/
│   │       └── action.yml
│   ├── workflows/
│   │   ├── dependency-check.yml
│   │   ├── dev-build.yml
│   │   ├── develop.yml
│   │   ├── property-tests.yml
│   │   ├── release.yml
│   │   └── semantic-pull-request.yml
│   ├── CODEOWNERS
│   ├── cargo-blacklist.txt
│   └── pull_request_template.md
├── .trunk/
│   ├── configs/
│   │   ├── .markdownlint.yaml
│   │   └── .rustfmt.toml
│   ├── plugins/
│   │   └── trunk
│   ├── .gitignore
│   ├── actions
│   ├── logs
│   ├── notifications
│   ├── out
│   ├── tools
│   └── trunk.yaml
├── .vscode/
│   ├── extensions.json
│   └── settings.json
├── .zed/
│   ├── debug.json
│   └── settings.json
├── benches/
│   ├── benches/
│   │   ├── dict_benchmark/
│   │   │   ├── dict_entry_bench.rs
│   │   │   ├── dict_hashers_comparison_bench.rs
│   │   │   └── dict_rehash_bench.rs
│   │   ├── float-benchmark/
│   │   │   └── float_bench.rs
│   │   ├── geo-benchmark/
│   │   │   ├── geo_bench.rs
│   │   │   └── geo_distance_bench.rs
│   │   ├── hll_benchmark/
│   │   │   ├── hll_bench.rs
│   │   │   ├── hll_hash_bench.rs
│   │   │   └── hll_sparse_bench.rs
│   │   ├── intset_benchmark/
│   │   │   └── intset_bench.rs
│   │   ├── listpack_benchmark/
│   │   │   ├── listpack_bench.rs
│   │   │   ├── listpack_clear_truncate_resize_bench.rs
│   │   │   └── remove_bench.rs
│   │   ├── quicklist_benchmark/
│   │   │   └── quicklist_bench.rs
│   │   ├── sds_benchmark/
│   │   │   ├── compare_sds_string_vec_bench.rs
│   │   │   └── sds_numeric_bench.rs
│   │   ├── skiplist_benchmark/
│   │   │   ├── concurrent_bench.rs
│   │   │   └── skiplist_bench.rs
│   │   ├── smarthash_benchmark/
│   │   │   └── smarthash_bench.rs
│   │   └── zdb-benchmark/
│   │       ├── codec_bench.rs
│   │       ├── compression_levels_bench.rs
│   │       ├── redis_rdb_comparison_bench.rs
│   │       ├── streaming_bench.rs
│   │       ├── varint_bench.rs
│   │       └── zdb_error_bench.rs
│   ├── Cargo.toml
│   └── README.md
├── book/
│   ├── src/
│   │   ├── auth/
│   │   │   ├── acl.md
│   │   │   ├── config.md
│   │   │   ├── manager.md
│   │   │   └── password.md
│   │   ├── commands/
│   │   │   ├── auth.md
│   │   │   ├── basic.md
│   │   │   ├── float.md
│   │   │   ├── hash.md
│   │   │   ├── int.md
│   │   │   ├── int_command.md
│   │   │   └── list.md
│   │   ├── database/
│   │   │   ├── command.md
│   │   │   ├── dict.md
│   │   │   ├── geo.md
│   │   │   ├── hll.md
│   │   │   ├── int.md
│   │   │   ├── listpack.md
│   │   │   ├── lua.md
│   │   │   ├── quicklist.md
│   │   │   ├── sds.md
│   │   │   ├── smarthash.md
│   │   │   ├── stream.md
│   │   │   └── types.md
│   │   ├── img/
│   │   ├── misc/
│   │   │   └── contributors.md
│   │   ├── network/
│   │   │   ├── zsp/
│   │   │   │   ├── frame/
│   │   │   │   │   ├── decoder.md
│   │   │   │   │   ├── encoder.md
│   │   │   │   │   ├── frame.md
│   │   │   │   │   └── zsp_types.md
│   │   │   │   ├── protocol/
│   │   │   │   │   ├── command.md
│   │   │   │   │   ├── parser.md
│   │   │   │   │   ├── protocol.md
│   │   │   │   │   └── serializer.md
│   │   │   │   └── zsp.md
│   │   │   ├── network.md
│   │   │   └── server.md
│   │   ├── pubsub/
│   │   │   ├── broker.md
│   │   │   ├── intern.md
│   │   │   ├── message.md
│   │   │   └── subscriber.md
│   │   ├── зумик_cli/
│   │   │   ├── зумик_cli.md
│   │   │   └── использование_в_командной_строке.md
│   │   ├── зумик_протокол_спецификации/
│   │   │   ├── cетевой_уровень.md
│   │   │   ├── inline_команды.md
│   │   │   ├── null_элементы_в_массивах.md
│   │   │   ├── большие_строки_zsp.md
│   │   │   ├── высокопроизводительный_парсер_протокола_зумик.md
│   │   │   ├── зумик_протокол_спецификации.md
│   │   │   ├── массивы_zsp.md
│   │   │   ├── множественные_команды_и_пайплайнинг.md
│   │   │   ├── описание_протокола_zsp.md
│   │   │   ├── отправка_команд_на_зумик_сервер.md
│   │   │   ├── ошибки_zsp.md
│   │   │   ├── простые_строки_zsp.md
│   │   │   └── целые_числа_zsp.md
│   │   ├── персистентность_в_зумик/
│   │   │   ├── взаимодействие_между_aof_и_zdb_персистентностью.md
│   │   │   ├── восстановление_после_катастрофы.md
│   │   │   ├── итак_что_же_использовать.md
│   │   │   ├── как_переключиться_на_aof_если_я_сейчас_использую_снимки_dump_zdb.md
│   │   │   ├── как_это_работает.md
│   │   │   ├── как_это_работает_aof.md
│   │   │   ├── насколько_надёжен_append_only_file.md
│   │   │   ├── недостатки_aof.md
│   │   │   ├── недостатки_zdb.md
│   │   │   ├── перезапись_журнала.md
│   │   │   ├── персистентность_в_зумик.md
│   │   │   ├── преимущества_aof.md
│   │   │   ├── преимущества_zdb.md
│   │   │   ├── резервное_копирование_данных_зумик.md
│   │   │   └── что_делать_если_мой_aof_повреждён.md
│   │   ├── 404.md
│   │   ├── SUMMARY.md
│   │   ├── architecture.md
│   │   ├── auth.md
│   │   ├── commands.md
│   │   ├── database.md
│   │   ├── faq.md
│   │   ├── getting-started.md
│   │   ├── installation.md
│   │   ├── introduction.md
│   │   ├── pubsub.md
│   │   ├── title-page
│   │   └── usage.md
│   ├── .gitignore
│   ├── README.md
│   └── book.toml
├── docs/
│   ├── images/
│   │   ├── figure_1.png
│   │   ├── figure_10.png
│   │   ├── figure_2.png
│   │   ├── figure_3.png
│   │   ├── figure_4.png
│   │   ├── figure_5.png
│   │   ├── figure_6.png
│   │   ├── figure_7.png
│   │   └── figure_8.png
│   ├── COMMANDS.md
│   ├── ELLIPSOID_THEORY.md
│   ├── ENGINE_MODEL.md
│   ├── PROJECT_STRUCTURE.md
│   ├── QUICK_START.md
│   ├── raft.md
│   └── skiplists.md
├── examples/
│   ├── src/
│   │   └── bin/
│   │       └── streaming_parser.rs
│   ├── Cargo.toml
│   └── README.md
├── fuzz/
│   ├── artifacts/
│   │   └── decode_value/
│   ├── corpus/
│   │   └── decode_value/
│   ├── .gitignore
│   ├── Cargo.lock
│   ├── Cargo.toml
│   └── README.md
├── scripts/
│   ├── prepare-release.sh
│   └── run_fuzz.sh
├── src/
│   ├── auth/
│   │   ├── session/
│   │   │   ├── cleanup.rs
│   │   │   ├── config.rs
│   │   │   ├── data.rs
│   │   │   ├── manager.rs
│   │   │   └── mod.rs
│   │   ├── acl.rs
│   │   ├── config.rs
│   │   ├── manager.rs
│   │   ├── mod.rs
│   │   ├── password.rs
│   │   └── tokens.rs
│   ├── bin/
│   │   └── zumic-cli.rs
│   ├── client/
│   │   ├── connection.rs
│   │   ├── core.rs
│   │   └── mod.rs
│   ├── command/
│   │   ├── auth.rs
│   │   ├── bitmap.rs
│   │   ├── execute.rs
│   │   ├── float.rs
│   │   ├── geo.rs
│   │   ├── hash.rs
│   │   ├── hll.rs
│   │   ├── int.rs
│   │   ├── keys.rs
│   │   ├── list.rs
│   │   ├── mod.rs
│   │   ├── pubsub.rs
│   │   ├── server.rs
│   │   ├── set.rs
│   │   ├── stream.rs
│   │   ├── string.rs
│   │   ├── timeseries.rs
│   │   └── zset.rs
│   ├── config/
│   │   ├── cluster.toml
│   │   ├── default.toml
│   │   ├── memory.toml
│   │   ├── mod.rs
│   │   ├── persistent.toml
│   │   └── settings.rs
│   ├── database/
│   │   ├── bitmap/
│   │   │   ├── bitmap_base.rs
│   │   │   ├── bitmap_common.rs
│   │   │   ├── bitmap_simd.rs
│   │   │   └── mod.rs
│   │   ├── dict/
│   │   │   ├── dict_base.rs
│   │   │   ├── entry.rs
│   │   │   └── mod.rs
│   │   ├── expire/
│   │   │   ├── expire_base.rs
│   │   │   └── mod.rs
│   │   ├── geo/
│   │   │   ├── geo_base.rs
│   │   │   ├── geo_distance.rs
│   │   │   ├── geo_hash.rs
│   │   │   ├── geo_rtree.rs
│   │   │   └── mod.rs
│   │   ├── hll/
│   │   │   ├── hll_base.rs
│   │   │   ├── hll_dense.rs
│   │   │   ├── hll_hash.rs
│   │   │   ├── hll_metrics.rs
│   │   │   ├── hll_sparse.rs
│   │   │   └── mod.rs
│   │   ├── intset/
│   │   │   ├── intset_base.rs
│   │   │   └── mod.rs
│   │   ├── listpack/
│   │   │   ├── listpack_base.rs
│   │   │   └── mod.rs
│   │   ├── quicklist/
│   │   │   ├── mod.rs
│   │   │   └── quicklist_base.rs
│   │   ├── sds/
│   │   │   ├── mod.rs
│   │   │   ├── sds_base.rs
│   │   │   └── sds_numeric.rs
│   │   ├── skiplist/
│   │   │   ├── concurrent.rs
│   │   │   ├── mod.rs
│   │   │   ├── safety.rs
│   │   │   ├── sharded.rs
│   │   │   └── skiplist_base.rs
│   │   ├── smarthash/
│   │   │   ├── mod.rs
│   │   │   └── smarthash_base.rs
│   │   ├── stream/
│   │   │   ├── mod.rs
│   │   │   └── stream_base.rs
│   │   ├── mod.rs
│   │   └── types.rs
│   ├── engine/
│   │   ├── raft/
│   │   │   ├── mod.rs
│   │   │   └── state_machine.rs
│   │   ├── zdb/
│   │   │   ├── compression.rs
│   │   │   ├── decode.rs
│   │   │   ├── encode.rs
│   │   │   ├── file.rs
│   │   │   ├── mod.rs
│   │   │   ├── streaming.rs
│   │   │   ├── tags.rs
│   │   │   └── varint.rs
│   │   ├── aof.rs
│   │   ├── aof_integrity.rs
│   │   ├── cluster.rs
│   │   ├── compaction.rs
│   │   ├── lua.rs
│   │   ├── memory.rs
│   │   ├── metrics.rs
│   │   ├── mod.rs
│   │   ├── persistent.rs
│   │   ├── rebalancer.rs
│   │   ├── recovery.rs
│   │   ├── sharding.rs
│   │   ├── slot_manager.rs
│   │   ├── storage.rs
│   │   ├── store.rs
│   │   └── zdb_protocol.rs
│   ├── error/
│   │   ├── auth.rs
│   │   ├── mod.rs
│   │   ├── network.rs
│   │   ├── parser.rs
│   │   ├── pubsub.rs
│   │   ├── slot_manager.rs
│   │   ├── system.rs
│   │   ├── zdb_version.rs
│   │   ├── zsp_decoder.rs
│   │   ├── zsp_encoder.rs
│   │   ├── zsp_parser.rs
│   │   └── zsp_serialization.rs
│   ├── logging/
│   │   ├── formats/
│   │   │   ├── compact.rs
│   │   │   ├── json.rs
│   │   │   ├── mod.rs
│   │   │   └── pretty.rs
│   │   ├── sinks/
│   │   │   ├── console.rs
│   │   │   ├── file.rs
│   │   │   ├── mod.rs
│   │   │   ├── network.rs
│   │   │   ├── rotation.rs
│   │   │   └── syslog.rs
│   │   ├── config.rs
│   │   ├── filters.rs
│   │   ├── formatter.rs
│   │   ├── handle.rs
│   │   ├── mod.rs
│   │   ├── slow_log.rs
│   │   └── slow_query_layer.rs
│   ├── modules/
│   │   ├── api.rs
│   │   ├── loader.rs
│   │   ├── mod.rs
│   │   ├── plugin_manager.rs
│   │   └── wasm.rs
│   ├── network/
│   │   ├── zsp/
│   │   │   ├── frame/
│   │   │   │   ├── decoder.rs
│   │   │   │   ├── encoder.rs
│   │   │   │   ├── mod.rs
│   │   │   │   └── zsp_types.rs
│   │   │   ├── protocol/
│   │   │   │   ├── command.rs
│   │   │   │   ├── mod.rs
│   │   │   │   ├── parser.rs
│   │   │   │   └── serializer.rs
│   │   │   └── mod.rs
│   │   ├── admin_commands.rs
│   │   ├── banner.rs
│   │   ├── connection.rs
│   │   ├── connection_registry.rs
│   │   ├── connection_state.rs
│   │   ├── mod.rs
│   │   └── server.rs
│   ├── pubsub/
│   │   ├── broker.rs
│   │   ├── intern.rs
│   │   ├── message.rs
│   │   ├── mod.rs
│   │   ├── pubsub_manager.rs
│   │   ├── subscriber.rs
│   │   └── zsp_integration.rs
│   ├── command_registry.rs
│   ├── db_context.rs
│   ├── lib.rs
│   └── main.rs
├── tests/
│   ├── advanced_generators/
│   │   └── mod.rs
│   ├── stress/
│   │   └── mod.rs
│   ├── README.md
│   ├── connection_integration.rs
│   ├── connection_shutdown_integration.rs
│   ├── connection_state_test.rs
│   ├── correctnes_integration_tests.rs
│   ├── dict_correctness_tests.rs
│   ├── dict_entry_tests.rs
│   ├── generators.rs
│   ├── geo_distance_integration_tests.rs
│   ├── geo_integration_tests.rs
│   ├── hll_integration_tests.rs
│   ├── hll_property_tests.rs
│   ├── memory_usage.rs
│   ├── property_tests.proptest-regressions
│   ├── property_tests.rs
│   ├── pub_sub.rs
│   ├── sds_correctness_tests.rs
│   ├── skiplist_integration_tests.rs
│   ├── skiplist_property_tests.rs
│   ├── skiplist_сoncurrency_tests.rs
│   ├── zsp_codec.rs
│   └── zsp_pubsub_integration.rs
├── crates/zumic-error/
│   ├── src/
│   │   ├── types/
│   │   │   ├── auth.rs
│   │   │   ├── client.rs
│   │   │   ├── cluster.rs
│   │   │   ├── memory.rs
│   │   │   ├── mod.rs
│   │   │   ├── network.rs
│   │   │   ├── persistent.rs
│   │   │   ├── pubsub.rs
│   │   │   ├── sds.rs
│   │   │   ├── storage.rs
│   │   │   ├── zdb_error.rs
│   │   │   └── zsp_error.rs
│   │   ├── ext.rs
│   │   ├── lib.rs
│   │   ├── macros.rs
│   │   ├── stack.rs
│   │   └── status_code.rs
│   ├── Cargo.toml
│   └── README.md
├── .editorconfig
├── .env.example
├── .gitattributes
├── .gitignore
├── AGENTS.md
├── AUTHOR.md
├── CHANGELOG.md
├── CLAUDE.md
├── CODE_OF_CONDUCT.md
├── CONTRIBUTING.md
├── Cargo.lock
├── Cargo.toml
├── GOVERNANCE.md
├── LICENSE.APACHE
├── LICENSE.MIT
├── README.md
├── SECURITY.md
├── build.rs
├── clippy.toml
├── codecov.yml
├── deny.toml
├── dump.rdb
├── justfile
├── rust-toolchain.toml
├── rustfmt.toml
├── taplo.toml
├── test_zdb_roundtrip.zdb
├── tombi.toml
└── zumic.aof
```

> Build artifacts and transient output (`target/`, `Flamegraph/`, generated
> `book/book/`, `fuzz/target/`, `results/`, `logs/`, `черновик/`, local `.env`
> and fuzz crash files) are omitted from the tree above.

---

## Целевая (финальная) структура

Ниже — не текущее состояние, а предлагаемая архитектура, к которой проект
должен прийти. Текущий `src/` остаётся модульным монолитом, но по мере роста
подсистемы выделяются в отдельные crates workspace. Это даёт явные границы,
ускоряет сборку и позволяет переиспользовать `protocol`, `engine` и `client`
независимо от сервера.

```text
zumic/
├── crates/
│   ├── zumic-error/              # общие типы ошибок, коды, контекст
│   │   └── src/{lib,types,status_code,macros,stack,ext}.rs
│   ├── zumic-protocol/           # ZSP: кадры, парсер, сериализация (без I/O)
│   │   └── src/
│   │       ├── frame/{decoder,encoder,types}.rs
│   │       ├── command/{command,parser,serializer}.rs
│   │       └── version.rs
│   ├── zumic-core/               # предметная модель и структуры данных
│   │   └── src/
│   │       ├── value/            # string, list, hash, set, zset, stream, ...
│   │       ├── database/{dict,sds,listpack,quicklist,intset,skiplist,
│   │       │             smarthash,bitmap,hll,geo,stream,zset,expire}
│   │       └── context.rs        # db_context, ключи, таймауты
│   ├── zumic-engine/             # движок хранения и персистентность
│   │   └── src/
│   │       ├── storage.rs        # StorageEngine + выбор бэкенда
│   │       ├── backend/{memory,persistent,cluster}.rs
│   │       ├── persistence/{aof,zdb}/
│   │       ├── cluster/{sharding,slot_manager,rebalancer,recovery}.rs
│   │       ├── raft/{mod,state_machine,log,transport}.rs
│   │       └── compaction.rs
│   ├── zumic-command/            # реестр, исполнение и команды по типам
│   │   └── src/{registry,execute}.rs + по файлу на тип данных
│   ├── zumic-auth/               # пользователи, ACL, сессии, токены
│   │   └── src/{acl,manager,password,tokens,audit}.rs + session/
│   ├── zumic-pubsub/             # брокер, подписчики, интеграция с ZSP
│   │   └── src/{broker,subscriber,message,intern,zsp_integration}.rs
│   ├── zumic-config/             # схемы, профили, загрузка и валидация
│   │   └── src/{settings,profiles,validate}.rs
│   ├── zumic-observability/      # метрики, health, tracing, profiling
│   │   └── src/{metrics,health,tracing,profiling}.rs
│   ├── zumic-modules/            # WASM/нативные плагины и их API
│   │   └── src/{api,loader,plugin_manager,wasm}.rs
│   ├── zumic-server/             # бинарь zumic: сеть, жизненный цикл, склейка
│   │   └── src/
│   │       ├── main.rs
│   │       ├── network/
│   │       │   ├── server.rs
│   │       │   ├── connection/{handler,registry,state}.rs
│   │       │   ├── admin_commands.rs
│   │       │   └── banner.rs
│   │       └── logging/          # конфиг, форматы, sinks, slow-log
│   ├── zumic-client/             # SDK клиента, переиспользуется CLI и тестами
│   │   └── src/{client,connection,pool,types}.rs
│   └── zumic-cli/                # бинарь zumic-cli
│       └── src/{main,repl,output,args}.rs
├── tests/                        # межкрейтовые и e2e-тесты
│   ├── integration/              # сеть, протокол, персистентность, кластер
│   ├── property/                 # proptest-сценарии
│   ├── stress/                   # нагрузочные и конкурентные сценарии
│   └── testkit/                  # генераторы, фикстуры, harness
├── benches/                      # criterion-бенчмарки по подсистемам
├── fuzz/                         # cargo-fuzz: ZSP, ZDB, команды
├── examples/                     # примеры использования client/engine
├── docs/                         # архитектура, engine model, протокол, операции
├── book/                         # пользовательская документация (mdBook)
├── scripts/                      # release, fuzz, миграции, локальные проверки
├── .github/                      # CI, release, issue/PR-шаблоны
├── Cargo.toml                    # [workspace] + общие зависимости/линты
├── Cargo.lock
├── rust-toolchain.toml
├── rustfmt.toml
├── clippy.toml
├── deny.toml
├── justfile
├── AGENTS.md
├── CONTRIBUTING.md
├── SECURITY.md
├── CHANGELOG.md
├── LICENSE.APACHE
├── LICENSE.MIT
└── README.md
```

### Направление зависимостей

```text
zumic-cli ──> zumic-client ──> zumic-protocol ──> zumic-error
zumic-server ──> zumic-command ──> zumic-engine ──> zumic-core ──> zumic-error
      │                │                  │
      │                └──> zumic-auth    └──> zumic-protocol
      ├──> zumic-auth
      ├──> zumic-pubsub ──> zumic-protocol
      ├──> zumic-config
      ├──> zumic-observability
      └──> zumic-modules ──> zumic-core
```

Правила:

1. `zumic-error` — листовой crate, не зависит ни от чего внутри workspace.
2. `zumic-protocol` знает только байты и ZSP, без Tokio, сети и хранилища.
3. `zumic-core` содержит модель данных, но не знает про сеть, диск и команды.
4. `zumic-engine` зависит от `core` и `protocol`, но не от `server` или
   `command`; персистентность скрыта за трейтами, чтобы `memory`/`persistent`/
   `cluster` были взаимозаменяемы.
5. `zumic-command` — единственное место, где команда превращается в вызов
   движка; он не знает про TCP и ZSP-транспорт.
6. `zumic-server` — единственное место, где собираются все подсистемы вместе;
   бизнес-логика в него не переезжает.
7. Циклические зависимости между crates запрещены; проверяются CI.

### Поэтапная миграция

1. Вынести `zumic-error` и `zumic-protocol` — самые независимые части.
2. Выделить `zumic-core` (структуры данных) и `zumic-engine` (хранение).
3. Отделить `zumic-command` (реестр и исполнение) от сетевого слоя.
4. Разделить `client` и `cli`; сервер оставить точкой сборки.
5. Вынести `auth`, `pubsub`, `config`, `observability`, `modules`.
6. Перенести `tests/`, `benches/`, `fuzz/` на новые crate-границы.
7. Включить проверку зависимостей в CI (`cargo-deny`/`cargo-machete`) и
   зафиксировать правила в `AGENTS.md` и `docs/ENGINE_MODEL.md`.

Пока crate не имеет самостоятельного потребителя, она может оставаться
модулем внутри `zumic-server` или `zumic-core`; выделение оправдано только
тогда, когда появляется реальная граница ответственности или повторное
использование.
