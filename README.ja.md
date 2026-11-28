# hc-resume

Linuxマシンの再起動や端末プロセスの消失後に、herdr-core（`hc`）の同じ端末で
Codex／Claude Codeの会話を復元するRust製ツールです。Mobile側の変更は不要です。

SessionStartフックで会話ID・作業ディレクトリ・端末とプロセスの識別情報を保存します。
シェルに足すプロンプトのフック（`hc-resume init`）が、エージェントが終了コード0で
終わったとき（`/exit` や Ctrl+C など）だけ記録を閉じます。シグナル、クラッシュ、
OSの停止、端末の消失では記録を残します。coreがkept端末を作り直すと、保存したIDで
`codex --no-daemon resume <id>` または `claude --resume <id>` を実行します。
常駐プロセスやサービスはありません。coreが再び起動したとき（Herdrの再接続など）に復元が始まります。

初回公開版は **0.1.0（alpha）** です。Linux x86_64／ARM64向けの配布物と
チェックサムを[リリース手順](docs/releasing.md)のパイプラインで生成します。

## ビルド・導入

Linux、herdr-core、プロンプトのフック用にfish・zsh・bashのいずれかが必要です。ビルドはRust 1.100以上。
実行時にPythonは不要です。まだalpha版です。

```sh
cargo build --release --locked
./target/release/hc-resume install --agents codex claude --dry-run
./target/release/hc-resume install --agents codex claude
```

続けてシェル設定に1行足します。hcの端末の外では何もしません。

```sh
hc-resume init fish | source          # ~/.config/fish/config.fish
eval "$(hc-resume init zsh)"          # ~/.zshrc
eval "$(hc-resume init bash)"         # ~/.bashrc
```

hcの中ではCodexを共有daemonなしで動かす必要があります。自分で `codex` の関数や
エイリアスを定義していなければ、この1行が `--no-daemon` を付ける関数を定義します
（`--no-codex` で無効化）。スクリプトやhcのテンプレートでは自分で `--no-daemon` を指定してください。

バイナリは `~/.local/lib/hc-resume/` にコピーされます。導入後はチェックアウトに
依存しません。`--codex`、`--claude` で実行ファイルの絶対パスを指定できます。
既存の独自shell設定は自動上書きしません。[移行手順](docs/installation.md)を参照してください。

導入したフックをエージェント側で確認してください。フックの信頼設定は変更しません。
hcはcoreを必要なときに起動し（SSHでは `hc connect`）、lingerも自分で扱います。
旧版のsystemdユニットは、再インストール時に停止・無効化・削除します。

```sh
hc run --keep            # シェルで codex や claude を起動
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
- 記録を閉じるのは、initの1行を入れたシェルのプロンプトで終了コード0を確認したときだけです。
  クラッシュ・強制終了した会話や、initのないシェルで動かした会話は残り、後の復元で再開されます。止めるには `hc-resume forget` を使います。
- 復元開始後30秒以内の失敗・中断は `attempting` のまま残し、自動再試行を抑止します。
- フックが実行される前に失われた会話IDは、hcだけでは復元できません。
- 元の起動フラグは引き継がず、エージェントの現在の設定を使います。

削除は、先にシェル設定から `hc-resume init` の行を外してから、`hc-resume uninstall --dry-run` で確認し、
`hc-resume uninstall` で実行します。管理対象の設定・バイナリ・旧版のユニットを削除し、記録とバックアップは残します。

詳細は[英語README](README.md)、[テスト手順](docs/testing.md)を参照してください。
ライセンスはMITです。
