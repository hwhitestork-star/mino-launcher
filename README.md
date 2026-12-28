# Mino — Minecraft Launcher

Лёгкий лаунчер Minecraft на Tauri 2 (Rust + WebView2) с онлайн-игрой через Radmin VPN, каталогом модов и **самообновлением** через GitHub Releases.

## Возможности

- Запуск любых версий Minecraft (Vanilla, Fabric, Forge), автоматическая загрузка Java и библиотек.
- Онлайн с друзьями через Radmin VPN: открытие мира для сети или локальный сервер в один клик.
- Каталог модов, модпаков, ресурс-паков и шейдеров, скины.
- Самообновление: лаунчер сам проверяет новую версию, скачивает `Mino.exe`, проверяет подпись Ed25519 и SHA-256 и заменяет себя (с резервной копией и откатом при сбое).
- Кастомный установщик `MinoSetup.exe`: ставит лаунчер в `%LOCALAPPDATA%\Programs\Mino`, создаёт ярлыки, добавляет деинсталлятор в «Установленные приложения» и (по желанию) исключение в Защитник Windows.

## Установка (MinoSetup.exe)

Скачайте `MinoSetup.exe` со страницы последнего релиза:
`https://github.com/hwhitestork-star/mino-launcher/releases/latest/download/MinoSetup.exe`

Что делает установщик:

1. Копирует лаунчер в `%LOCALAPPDATA%\Programs\Mino` (папку можно изменить в окне установки).
2. Добавляет папку установки, папку обновлений `%APPDATA%\MinoLauncher\updates` и сам установщик в исключения Защитника Windows — для этого появится одно окно контроля учётных записей (UAC), нажмите «Да». Если отменить — установка продолжится, но Защитник может принять неподписанный `Mino.exe` за вирус и удалить его (ложное срабатывание `Trojan:Win32/Bearfoos.A!ml`).
3. Создаёт ярлыки на рабочем столе и в меню «Пуск».
4. Записывает деинсталлятор `uninstall.exe` и запись в реестре (`HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Mino`), поэтому Mino появляется в «Установленные приложения».
5. По желанию сразу запускает лаунчер.

Профиль и данные хранятся в `%APPDATA%\MinoLauncher`, игра — в `%APPDATA%\.minecraft`. Установщик и деинсталлятор их не трогают (если при удалении не отметить «Также удалить мои данные»).

Удаление: «Параметры → Приложения → Установленные приложения → Mino → Удалить» либо запустить `uninstall.exe` из папки установки. Либо молча: `uninstall.exe --uninstall --quiet`.

Если при запуске `MinoSetup.exe` Windows SmartScreen пишет «Система Windows защитила ваш компьютер», нажмите «Подробнее» → «Выполнить в любом случае» (файл без платной подписи, это нормально).

## Сборка

Нужны Rust (GNU или MSVC toolchain) и Windows. Node.js не требуется — интерфейсы встроены в exe.

```powershell
cargo build --release --offline   # или без --offline, если крейты ещё не скачаны
Copy-Item target\release\mino-launcher.exe Mino.exe

# установщик (встраивает уже собранный target\release\mino-launcher.exe)
cargo build --release --manifest-path installer\Cargo.toml
# результат: installer\target\release\mino-setup.exe
```

Переменные сборки установщика: `MINO_VERSION` — версия лаунчера (по умолчанию берётся из `Cargo.toml`), `MINO_APP_EXE` — путь к встраиваемому `Mino.exe` (по умолчанию `target\release\mino-launcher.exe`).

## Как выходит новая версия

Обновления публикуются автоматически через GitHub Actions (`.github/workflows/release.yml`) при пуше тега `vX.Y.Z`.

1. Поднять версию в трёх местах (и обновить `Cargo.lock`):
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
4. Workflow соберёт `Mino.exe`, посчитает SHA-256, подпишет `latest.json` приватным ключом из секрета `UPDATE_PRIVATE_KEY`, соберёт установщик `MinoSetup.exe` (с встроенным `Mino.exe` той же версии) и создаст GitHub Release с файлами `Mino.exe`, `MinoSetup.exe` и `latest.json`.

Установленный лаунчер при следующем запуске увидит `latest.json` по адресу
`https://github.com/<owner>/mino-launcher/releases/latest/download/latest.json`,
проверит подпись встроенным публичным ключом и предложит обновиться. Самообновление заменяет `Mino.exe` прямо в папке установки (`%LOCALAPPDATA%\Programs\Mino`), ярлыки и деинсталлятор при этом остаются рабочими.

### Ключи подписи обновлений

- Публичный ключ встроен в `src/updater.rs` (`UPDATE_PUBLIC_KEY`).
- Приватный ключ хранится только в GitHub Secrets под именем `UPDATE_PRIVATE_KEY` (Settings → Secrets and variables → Actions). В репозиторий его коммитить нельзя.
- Потеря приватного ключа означает, что уже установленные лаунчеры не смогут принять новые обновления (подпись не сойдётся) — ключ нужно хранить в надёжном месте.
- Сгенерировать новую пару ключей: `cargo run --bin mino-sign -- generate <папка>` (после смены ключа потребуется вручную установить версию с новым публичным ключом).

## Проверка обновления вручную

В настройках лаунчера: «🔄 Проверить обновления». Там же можно выключить автопроверку при запуске.
