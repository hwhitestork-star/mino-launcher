# Mino — Minecraft Launcher

Лёгкий лаунчер Minecraft на Tauri 2 (Rust + WebView2) с онлайн-игрой через Radmin VPN, каталогом модов и **самообновлением** через GitHub Releases.

## Возможности

- Запуск любых версий Minecraft (Vanilla, Fabric, Forge), автоматическая загрузка Java и библиотек.
- Онлайн с друзьями через Radmin VPN: открытие мира для сети или локальный сервер в один клик.
- Каталог модов, модпаков, ресурс-паков и шейдеров, скины.
- Самообновление: лаунчер сам проверяет новую версию, скачивает `Mino.exe`, проверяет подпись Ed25519 и SHA-256 и заменяет себя (с резервной копией и откатом при сбое).

## Сборка

Нужны Rust (GNU или MSVC toolchain) и Windows. Node.js не требуется — интерфейс встроен в exe.

```powershell
cargo build --release --offline   # или без --offline, если крейты ещё не скачаны
Copy-Item target\release\mino-launcher.exe Mino.exe
```

Профиль и данные хранятся в `%APPDATA%\MinoLauncher`, игра — в `%APPDATA%\.minecraft`.

## Как выходит новая версия

Обновления публикуются автоматически через GitHub Actions (`.github/workflows/release.yml`) при пуше тега `vX.Y.Z`.

1. Поднять версию в трёх местах:
   - `Cargo.toml` → `version = "X.Y.Z"`
   - `tauri.conf.json` → `"version": "X.Y.Z"`
   - `ui/index.html` → `Mino vX.Y.Z` (подпись в сайдбаре)
2. Обновить `RELEASE_NOTES.md` — этот текст попадёт в баннер обновления и в описание релиза.
3. Закоммитить и поставить тег:
   ```powershell
   git add -A
   git commit -m "Release vX.Y.Z"
   git tag vX.Y.Z
   git push origin main
   git push origin vX.Y.Z
   ```
4. Workflow соберёт `Mino.exe`, посчитает SHA-256, подпишет `latest.json` приватным ключом из секрета `UPDATE_PRIVATE_KEY` и создаст GitHub Release с файлами `Mino.exe` и `latest.json`.

Установленный лаунчер при следующем запуске увидит `latest.json` по адресу
`https://github.com/<owner>/mino-launcher/releases/latest/download/latest.json`,
проверит подпись встроенным публичным ключом и предложит обновиться.

### Ключи подписи обновлений

- Публичный ключ встроен в `src/updater.rs` (`UPDATE_PUBLIC_KEY`).
- Приватный ключ хранится только в GitHub Secrets под именем `UPDATE_PRIVATE_KEY` (Settings → Secrets and variables → Actions). В репозиторий его коммитить нельзя.
- Потеря приватного ключа означает, что уже установленные лаунчеры не смогут принять новые обновления (подпись не сойдётся) — ключ нужно хранить в надёжном месте.
- Сгенерировать новую пару ключей: `cargo run --bin mino-sign -- generate <папка>` (после смены ключа потребуется вручную установить версию с новым публичным ключом).

## Проверка обновления вручную

В настройках лаунчера: «🔄 Проверить обновления». Там же можно выключить автопроверку при запуске.
