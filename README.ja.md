# hc-resume

Linux／macOSマシンの再起動や端末プロセスの消失後に、herdr-core（`hc`）の同じ端末で
Codex／Claude Codeの会話を復元するRust製ツールです。Mobile側の変更は不要です。

SessionStartフックで会話ID・作業ディレクトリ・端末の識別情報を保存します。
シェルに足すプロンプトのフック（`hc-resume init`）が、エージェントが終了コード0で
終わったとき（`/exit` や Ctrl+C など）だけ記録を閉じます。シグナル、クラッシュ、
OSの停止、端末の消失では記録を残します。coreがkept端末を作り直すと、保存したIDで
`codex --no-daemon resume <id>` または `claude --resume <id>` を実行します。
常駐プロセスやサービスはありません。coreが再び起動したとき（Herdrの再接続など）に復元が始まります。

現在のバージョンは **0.2.0（alpha）** です。Linux／macOS（x86_64・ARM64）向けの配布物と
チェックサムを[リリース手順](docs/releasing.md)のパイプラインで生成します。

## ビルド・導入

LinuxかmacOS、herdr-core、プロンプトのフック用にfish・zsh・bashのいずれかが必要です。ビルドはRust 1.100以上。
macOSでの注意点は[導入手順](docs/installation.md#macos)を参照してください。
まだalpha版です。

```sh
cargo install --path . --locked
hc-resume install --agents codex claude --dry-run
hc-resume install --agents codex claude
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

バイナリは `PATH` の通った場所に置いてください。フックとcoreのshell設定はそのパスを参照するので、
同じ場所でバイナリを更新すれば入れ直しは不要です。導入後はチェックアウトに依存しません。設定ファイルはありません。戻すエージェントは端末の `PATH` から
名前で起動し、起動したときの設定ディレクトリの環境変数を付けます。
既存の独自shell設定は自動上書きしません。[インストール手順](docs/installation.md)を参照してください。

導入したフックをエージェント側で確認してください。フックの信頼設定は変更しません。
hcはcoreを必要なときに起動し（SSHでは `hc connect`）、lingerも自分で扱います。
0.3.0以前から上げる場合は、先に古い `hc-resume uninstall` を実行してから入れ直してください。

```sh
hc run --keep            # シェルで codex や claude を起動
hc-resume status
```

`hc-resume record --agent claude t2 <会話UUID>` で手動登録、
`hc-resume forget t2` で復元解除できます。

## テスト

```sh
make check        # Rustテスト・fmt・Clippy・プロセスの回帰テスト
HC_BIN=/absolute/path/to/hc make integration  # 隔離した実hcを使う。cc、nodeが必要
```

復元の可否と記録を閉じる規則は、仕様ケース `tests/spec/recovery.json` で検証します。
Rust版は実hcを使ったCodex／Claudeの復元、Ctrl+C、通常終了、Claudeのnative／npm、
子エージェント除外、会話切替、復元中フックの結合テストに対応しています。

フックだけの版で、Codexの実マシン（Linux ARM64）再起動後の復元を確認済みです。
実hcを使った結合テストはLinux（x86_64）とmacOS（ARM64）のhc 0.1.23で通っています（hc 0.1.22ではLinux ARM64でも確認済み）。
実Claudeでの動作確認はまだです。結合テストのエージェントはフィクスチャです。

## 制約

- 保存済み会話を開き直します。プロセスメモリや未完了コマンドは復元しません。
- 記録を閉じるのは終了コード0のときだけです。確認するのは、initの1行を入れたシェルのプロンプトか、
  復元したエージェントを見守る復元シェル自身です。クラッシュ・強制終了した会話や、initのないシェルから
  起動した会話は残り、後の復元で再開されます。止めるには `hc-resume forget` を使います。
- 復元開始後30秒以内の失敗・中断は `attempting` のまま残し、自動再試行を抑止します。
- フックが実行される前に失われた会話IDは、hcだけでは復元できません。
- 元の起動フラグは引き継がず、エージェントの現在の設定を使います。
- 同じエージェントに別の復元手段を併用しないでください。たとえばClaudeにOSC 7577で再開コマンドを
  通知させるアダプタ（subils/Comebackなど）を入れると、hcとhc-resumeが同じ会話を二重にresumeします。

削除は、先にシェル設定から `hc-resume init` の行を外してから、`hc-resume uninstall --dry-run` で確認し、
`hc-resume uninstall` で実行します。管理対象の設定を削除し、記録とバックアップは残します。
バイナリは入れた方法で削除してください。coreが参照している間に消すと、hcの端末が起動できなくなります。

詳細は[英語README](README.md)、[テスト手順](docs/testing.md)を参照してください。
ライセンスはMITです。
