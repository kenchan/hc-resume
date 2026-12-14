# hc-resume（アーカイブ済み）

**このプロジェクトはメンテナンスを終了しました。** herdr-core は、kept の端末を
[OSC 7577（Program Resume Protocol）](https://www.superlogical.com/rex/docs/build/program-resume)
で自分で戻します。プログラムが自分の再開コマンドを端末に伝えておくと、再起動・
クラッシュ・coreの停止のあとで、hcがそのコマンドを同じ端末で実行します。こちらを使ってください。

- **Claude Code:** [Comeback](https://github.com/subils/Comeback) を入れてください。
  `claude --resume <セッションID>` を OSC 7577 で伝える Claude Code のプラグインです。
  Claude Code 本体はまだ対応していません（[anthropics/claude-code#112408](https://github.com/anthropics/claude-code/issues/112408)）。
- **Codex CLI:** 0.176.0 以降は本体が OSC 7577 を伝えます。追加のインストールは不要です。
- 端末は `hc run --keep` で起動してください（herdr-core 0.1.23 以降）。

## hc-resume からの移行

Comeback を入れる前、または Codex を 0.176.0 以降に上げる前に `hc-resume uninstall`
を実行してください。そうしないと、hcとhc-resumeが同じ会話を二重に戻します。
uninstall は管理しているフックと herdr-core の `shell` 設定を外します。そのあと、
シェル設定の `hc-resume init` の行とバイナリを削除してください。
`~/.local/state/hc-resume` の記録はもう使われないので、削除してかまいません。

最後のリリースは [v0.3.0](https://github.com/kenchan/hc-resume/releases/tag/v0.3.0) です。
コードは参照用に MIT ライセンスのまま残します（[LICENSE](LICENSE)）。
