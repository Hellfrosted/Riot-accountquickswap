# ast-grep rules

Add project-specific ast-grep rule files (`*.yml`) to this directory.

The Zed ast-grep extension does not register GDScript, so rules here cannot
provide diagnostics for `.gd` files. Use ast-grep only for languages supported
by both the extension and the installed CLI.
