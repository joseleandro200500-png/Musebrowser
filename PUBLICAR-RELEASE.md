# Publicar uma release do Muse Browser (atualização automática)

O navegador verifica `https://api.github.com/repos/{OWNER}/{REPO}/releases/latest`
ao abrir e a cada ~6 horas. Se a tag for maior que a versão instalada, ele
baixa o asset `MuseBrowser.exe`, confere o SHA-256 (se houver o asset
`MuseBrowser.exe.sha256`) e oferece **Menu → Reiniciar para atualizar**.
Nada é aplicado sem o usuário clicar.

## 1. Configurar o repositório (uma vez)

Crie um repositório **público** no GitHub (ex.: `muse-browser`) e informe o
navegador de um destes jeitos:

- **Sem recompilar** (recomendado): crie o arquivo
  `%APPDATA%\MuseBrowser\atualizacao.json` com:

  ```json
  {"repo": "SEU-USUARIO/muse-browser"}
  ```

  trocando `SEU-USUARIO` pelo seu usuário do GitHub.

- **No código**: troque a constante `DEFAULT_REPO` em
  `crates/app/src/update.rs` e recompile. O `atualizacao.json`, quando
  existe e é válido, tem prioridade sobre a constante.

Enquanto o repositório for o placeholder `SEU-USUARIO/muse-browser` (e não
houver `atualizacao.json`), a verificação fica desligada e só registra isso
no `log.txt`.

## 2. Gerar o executável e o hash

```bash
# na raiz do projeto (Linux, compilação cruzada para Windows)
./compilar-linux-cross.sh
sha256sum MuseBrowser.exe > MuseBrowser.exe.sha256
```

O arquivo `.sha256` deve conter o hash em hexadecimal (o formato padrão do
`sha256sum`, `HASH  MuseBrowser.exe`, serve). Se a release trouxer esse
arquivo, o navegador **exige** que ele confira; divergiu, descarta a
atualização. Publique sempre os dois arquivos juntos.

## 3. Criar a release

Com o [GitHub CLI](https://cli.github.com/) autenticado (`gh auth login`),
na pasta do repositório clonado:

```bash
gh release create v1.16.0 MuseBrowser.exe MuseBrowser.exe.sha256 \
  --title "Muse Browser 1.16.0" \
  --notes "Novidades desta versão..."
```

Regras para o navegador reconhecer a atualização:

- A **tag** deve ser `vX.Y.Z` maior que a versão instalada
  (ex.: instalada `1.16.0`, tag `v1.16.1` ou `v1.17.0`).
- O asset do programa deve se chamar exatamente **`MuseBrowser.exe`**.
- O asset de conferência, se publicado, deve se chamar exatamente
  **`MuseBrowser.exe.sha256`**.
- A release precisa ser a **mais recente** (não rascunho, não pré-release:
  o endpoint `/releases/latest` ignora as duas).

## 4. Como chega no usuário

1. Ao abrir (e a cada ~6 h), o navegador consulta a release mais recente.
2. Havendo versão nova, baixa em segundo plano e avisa com um toast.
3. **Menu → Reiniciar para atualizar** troca o executável (o antigo vira
   `MuseBrowser.exe.old`, apagado na abertura seguinte) e reabre o
   navegador já na versão nova, restaurando as guias.
4. **Menu → Verificar atualizações** força a consulta na hora; o estado
   aparece em **Configurações** e em **Sobre o Muse Browser**.

Se algo falhar (sem internet, hash divergente, pasta sem permissão de
escrita), o navegador continua na versão atual e registra o motivo em
`%APPDATA%\MuseBrowser\log.txt`, sem senhas, cookies ou tokens.
