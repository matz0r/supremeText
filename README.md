# supremeText
<img src="assets/icon.png" alt="supremeText logo" width="42">

supremeText is a text editor for Linux and Windows, inspired by Sublime Text. It shows two files side by side, in a LEFT and a RIGHT pane.

![supremeText with line numbers and a minimap beside the code in the left pane and a Markdown preview in the right one](assets/screenshot.png)

## Features

- Two panes, each with its own list of open files. Click a file to show it. Drag files to sort them or to move them to the other pane.
- Drag the divider between the LEFT and RIGHT file lists up or down to resize them. Drag the divider between editors sideways. Double-click either divider to reset it to the middle.
- Files save themselves when you click elsewhere or switch to another window. New texts stay unsaved until you save them, and are still there after a restart.
- If another program changes an open file, supremeText shows the new text. If you have changes too, it asks which to keep.
- Syntax highlighting with Sublime Text grammars and optional word wrap.
- Use the two buttons after **Wrap long lines** to toggle the minimap and line numbers in both editors. The minimap highlights the visible part of each document. Click or drag it to scroll.
- GitHub Flavored Markdown: `.md` files and unsaved texts are shown formatted while you type, with the marks such as `**` hidden (the `#` button shows them). Toolbar buttons for common formatting in the pane in use, and a preview with tables, task lists, and alerts.
- Search and replace, with regular expressions.
- Choose a light or dark theme, or follow your system setting.
- Install for your user account and optionally check for updates.

Pictures from the web are not loaded in the Markdown preview; it shows a link instead.

## Keyboard shortcuts

| Keys | Action |
| --- | --- |
| Ctrl+N, Ctrl+O | New text, open files (in the pane used last) |
| Ctrl+S, Ctrl+Shift+S | Save, save as |
| Ctrl+W | Close |
| Ctrl+1, Ctrl+2 | Go to the LEFT or RIGHT pane |
| Ctrl+Tab, Ctrl+Shift+Tab | Next or previous file in the pane |
| Ctrl+F, Ctrl+H | Search, replace |
| F3, Shift+F3 | Next or previous match |
| Ctrl+G | Go to line |
| Ctrl+Shift+D, Ctrl+Shift+K | Duplicate or delete lines |
| Ctrl+Shift+Up, Ctrl+Shift+Down | Move lines |
| Ctrl+/ | Comment lines out or in |
| Tab, Shift+Tab | Indent, unindent |
| Ctrl+B, Ctrl+I, Ctrl+K | Bold, italic, link (Markdown) |
| Ctrl+Shift+M | Markdown preview |
| Ctrl+click | Open a link in formatted Markdown |
| Ctrl++, Ctrl+-, Ctrl+0 | Zoom |

## Limits

- Files up to 32 MB open. Those over 1 MB have no syntax colors.
- There is one cursor; multiple text selections are not supported.
