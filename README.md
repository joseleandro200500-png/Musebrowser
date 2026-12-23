# Muse Browser

Navegador para Windows escrito em **Rust**, usando o motor **Chromium**
do WebView2 (o mesmo do Microsoft Edge, já presente no Windows 11).
Por isso o `.exe` é leve: ele não embute uma cópia do Chromium, usa a
que o Windows já tem — e que recebe atualizações de segurança pela
Microsoft.

## Como usar

1. Baixe `MuseBrowser.exe` (arquivo único, sem DLL ao lado).
2. Dê duplo clique. Não precisa instalar nada; pode deixar o `.exe`
   onde quiser, inclusive na Área de Trabalho.
3. Se o Windows SmartScreen avisar que o programa é desconhecido
   (ele não tem assinatura digital), clique em **Mais informações →
   Executar assim mesmo**.

Requisito: Windows 10/11 com o **Microsoft Edge WebView2 Runtime**
(no Windows 11 ele já vem instalado). Se faltar, o próprio navegador
avisa e pede para instalar o runtime gratuito da Microsoft.

Também dá para abrir direto em um site:

```
MuseBrowser.exe youtube.com
```

## O que ele faz

- Guias (abrir, fechar, trocar, reabrir a última fechada com
  Ctrl+Shift+T; link com `target=_blank`/Ctrl+clique abre em nova guia)
- Barra de endereço inteligente: `youtube.com` vira
  `https://youtube.com`, `localhost:3000` vira `http://localhost:3000`
  e texto com espaços vira busca no Google
- Voltar, avançar, recarregar, página inicial com atalhos
- Favoritos (estrela ou Ctrl+D) e histórico, salvos no seu PC
- Zoom (Ctrl + / − / 0, ou pelo menu), localizar na página (Ctrl+F),
  imprimir (Ctrl+P) e DevTools (F12)
- **Extensões da Chrome Web Store**: menu ⋮ → Extensões → Chrome Web
  Store, escolha a extensão e instale; o download `.crx` é interceptado,
  descompactado em `%APPDATA%\MuseBrowser\Extensoes` e carregado no
  perfil. Também dá para instalar um arquivo `.crx`/`.zip` pelo mesmo
  painel. Extensões instaladas aparecem no painel, com abertura da
  página/popup da extensão.
- Downloads pelo gerenciador padrão do Chromium
- Login/cookies persistentes: o perfil fica em
  `%APPDATA%\MuseBrowser\Perfil` e favoritos/histórico em
  `%APPDATA%\MuseBrowser\dados.json`

### Atalhos

| Atalho | Ação |
| --- | --- |
| Ctrl+T / Ctrl+W | Nova guia / fechar guia |
| Ctrl+Shift+T | Reabrir guia fechada |
| Ctrl+Tab / Ctrl+Shift+Tab | Próxima / guia anterior |
| Ctrl+L | Barra de endereço |
| Ctrl+F | Localizar na página |
| Ctrl+D | Favoritar |
| Ctrl+R ou F5 | Recarregar |
| Alt+← / Alt+→ | Voltar / avançar |
| Ctrl + / − / 0 | Zoom |
| Ctrl+P | Imprimir |
| F12 | DevTools |

## Limitações honestas (v1.0)

- Não é um fork do Chromium: é um navegador próprio sobre o motor
  Chromium do WebView2. Extensões funcionam pelo suporte do WebView2
  (requer runtime 120+); extensões que dependem de APIs exclusivas do
  Chrome podem não funcionar por completo.
- Sem sincronização entre dispositivos e sem gerenciador de senhas
  próprio.
- Fechar a última guia abre uma página inicial nova em vez de sair
  (para um Ctrl+W acidental não fechar tudo).

## Como compilar

No Windows, com o Rust instalado (rustup):

```powershell
cargo build --release -p muse-browser
# resultado: target\release\MuseBrowser.exe
```

Testes da lógica de endereços (qualquer sistema):

```bash
cargo test -p muse-browser-core
```

## Arquitetura

- `crates/core` — lógica pura (interpretar o que foi digitado na barra
  de endereço), sem dependências, com testes.
- `crates/app` — janela e eventos com `tao`, motor Chromium com `wry`
  (WebView2 no Windows). A barra de guias/ferramentas é uma página HTML
  embutida em uma webview filha, falando com o Rust por IPC; cada guia
  é outra webview filha. Mensagens vindas das páginas carregam um token
  por guia que os scripts do site não conhecem, então um site não
  consegue fingir comandos da interface.
