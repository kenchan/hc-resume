# hc-resume

Linuxマシンの再起動や端末プロセスの消失後に、herdr-core（`hc`）の同じ端末で
Codex／Claude Codeの会話を復元するRust製ツールです。Mobile側の変更は不要です。

SessionStartフックで会話ID・作業ディレクトリ・端末とプロセスの識別情報を保存し、
systemdユーザーサービスが5秒ごとに状態を監視します。coreがkept端末を作り直すと、
保存したIDで `codex --no-daemon resume <id>` または `claude --resume <id>` を実行します。
通常終了・keep解除・明示的に閉じた端末は復元対象から外れます。

初回公開版は **0.1.0（alpha）** です。Linux x86_64／ARM64向けの配布物と
チェックサムを[リリース手順](docs/releasing.md)のパイプラインで生成します。

## ビルド・導入

Linux、systemd、herdr-coreが必要です。ビルドはRust 1.100以上。
実行時にPythonは不要です。まだalpha版です。

```sh
cargo build --release --locked
./target/release/hc-resume install --agents codex claude --dry-run
./target/release/hc-resume install --agents codex claude --enable
```

バイナリは `~/.local/lib/hc-resume/` にコピーされます。導入後はチェックアウトに
依存しません。`--hc`、`--codex`、`--claude` で実行ファイルの絶対パスを指定できます。
既存の独自shell設定は自動上書きしません。[移行手順](docs/installation.md)を参照してください。

導入したフックをエージェント側で確認してください。フックの信頼設定は変更しません。
ログイン前からユーザーサービスを起動するには、必要に応じてlingerを有効にします。

```sh
loginctl show-user "$USER" -p Linger
sudo loginctl enable-linger "$USER"
hc run --keep codex
hc-resume status
```

`hc-resume record --agent claude t2 <会話UUID>` で手動登録、
`hc-resume forget t2` で復元解除できます。

## テスト

```sh
make check        # Rustテスト・fmt・Clippy・Python参照実装のテスト
make integration  # 隔離した実hcを使う。hc、Python、cc、nodeが必要
```

元のPython実装とテストは `tests/reference/` に保存しています。
共通の仕様ケース `tests/spec/recovery.json` をPythonとRustの両方で検証します。
Rust版は実hcを使ったCodex／Claudeの復元、Ctrl+C、通常終了、Claudeのnative／npm、
子エージェント除外、会話切替、復元中フックの結合テストに対応しています。

Python試作版とRust試作版で、Codexの実マシン再起動後の復元を確認済みです。
実Claudeでの動作確認はまだです。結合テストのエージェントはフィクスチャです。

## 制約

- 保存済み会話を開き直します。プロセスメモリや未完了コマンドは復元しません。
- 手動起動したエージェントの通常終了から10〜15秒ほどは、突然の電源断で再開される可能性があります。
- 復元開始後30秒以内の失敗・中断は `attempting` のまま残し、自動再試行を抑止します。
- フックが実行される前に失われた会話IDは、hcだけでは復元できません。
- 元の起動フラグは引き継がず、エージェントの現在の設定を使います。

削除は `hc-resume uninstall --dry-run` で確認し、`hc-resume uninstall` で実行します。
管理対象の設定・バイナリ・サービスを削除し、記録とバックアップは残します。

詳細は[英語README](README.md)、[テスト手順](docs/testing.md)を参照してください。
ライセンスはMITです。
