import FolderTypeSrc from "@iconify-icons/vscode-icons/folder-type-src";
import FolderTypeDocs from "@iconify-icons/vscode-icons/folder-type-docs";
import FolderTypeScript from "@iconify-icons/vscode-icons/folder-type-script";
import FolderTypeTest from "@iconify-icons/vscode-icons/folder-type-test";
import FolderTypeNode from "@iconify-icons/vscode-icons/folder-type-node";
import FolderTypeGit from "@iconify-icons/vscode-icons/folder-type-git";
import FolderTypeGithub from "@iconify-icons/vscode-icons/folder-type-github";
import FileTypeNode from "@iconify-icons/vscode-icons/file-type-node";
import FileTypeNpm from "@iconify-icons/vscode-icons/file-type-npm";
import FileTypeGit from "@iconify-icons/vscode-icons/file-type-git";
import FileTypeTsconfig from "@iconify-icons/vscode-icons/file-type-tsconfig";
import FileTypeRust from "@iconify-icons/vscode-icons/file-type-rust";
import FileTypeConfig from "@iconify-icons/vscode-icons/file-type-config";
import FileTypeTypescript from "@iconify-icons/vscode-icons/file-type-typescript";
import FileTypeReactts from "@iconify-icons/vscode-icons/file-type-reactts";
import FileTypeJs from "@iconify-icons/vscode-icons/file-type-js";
import FileTypeReactjs from "@iconify-icons/vscode-icons/file-type-reactjs";
import FileTypeVue from "@iconify-icons/vscode-icons/file-type-vue";
import FileTypePython from "@iconify-icons/vscode-icons/file-type-python";
import FileTypeHtml from "@iconify-icons/vscode-icons/file-type-html";
import FileTypeCss from "@iconify-icons/vscode-icons/file-type-css";
import FileTypeMarkdown from "@iconify-icons/vscode-icons/file-type-markdown";
import FileTypeJson from "@iconify-icons/vscode-icons/file-type-json";
import FileTypeText from "@iconify-icons/vscode-icons/file-type-text";
import FileTypeImage from "@iconify-icons/vscode-icons/file-type-image";
import FileTypeSvg from "@iconify-icons/vscode-icons/file-type-svg";
import FileTypeToml from "@iconify-icons/vscode-icons/file-type-toml";
import FileTypeYaml from "@iconify-icons/vscode-icons/file-type-yaml";
import FileTypeJava from "@iconify-icons/vscode-icons/file-type-java";
import FileTypeGo from "@iconify-icons/vscode-icons/file-type-go";
import FileTypeCpp from "@iconify-icons/vscode-icons/file-type-cpp";
import FileTypeCsharp from "@iconify-icons/vscode-icons/file-type-csharp";
import FileTypeSql from "@iconify-icons/vscode-icons/file-type-sql";
import FileTypePdf from "@iconify-icons/vscode-icons/file-type-pdf";
import FileTypeShell from "@iconify-icons/vscode-icons/file-type-shell";
import DefaultFile from "@iconify-icons/vscode-icons/default-file";
import DefaultFolder from "@iconify-icons/vscode-icons/default-folder";
import DefaultFolderOpened from "@iconify-icons/vscode-icons/default-folder-opened";

const folders = new Map(Object.entries({
  "src": FolderTypeSrc,
  "docs": FolderTypeDocs,
  "scripts": FolderTypeScript,
  "test": FolderTypeTest, "tests": FolderTypeTest,
  "node_modules": FolderTypeNode,
  ".git": FolderTypeGit,
  ".github": FolderTypeGithub,
}));

const names = new Map(Object.entries({
  "package.json": FileTypeNode,
  "package-lock.json": FileTypeNpm,
  ".gitignore": FileTypeGit, ".gitattributes": FileTypeGit,
  "tsconfig.json": FileTypeTsconfig,
  "cargo.toml": FileTypeRust, "cargo.lock": FileTypeRust,
  "bun.lock": FileTypeConfig,
}));

const extensions = new Map(Object.entries({
  "ts": FileTypeTypescript, "mts": FileTypeTypescript, "cts": FileTypeTypescript,
  "tsx": FileTypeReactts,
  "js": FileTypeJs, "cjs": FileTypeJs, "mjs": FileTypeJs,
  "jsx": FileTypeReactjs,
  "vue": FileTypeVue,
  "rs": FileTypeRust,
  "py": FileTypePython,
  "html": FileTypeHtml, "htm": FileTypeHtml,
  "css": FileTypeCss,
  "md": FileTypeMarkdown, "mdx": FileTypeMarkdown,
  "json": FileTypeJson, "jsonc": FileTypeJson,
  "txt": FileTypeText,
  "jpg": FileTypeImage, "jpeg": FileTypeImage, "png": FileTypeImage, "webp": FileTypeImage, "gif": FileTypeImage, "bmp": FileTypeImage, "ico": FileTypeImage,
  "svg": FileTypeSvg,
  "toml": FileTypeToml,
  "yml": FileTypeYaml, "yaml": FileTypeYaml,
  "java": FileTypeJava,
  "go": FileTypeGo,
  "cpp": FileTypeCpp, "h": FileTypeCpp,
  "cs": FileTypeCsharp,
  "sql": FileTypeSql,
  "pdf": FileTypePdf,
  "sh": FileTypeShell,
  "lock": FileTypeConfig,
}));

export function treeIcon(name: string, directory = false, open = false) {
  const key = name.toLowerCase();
  if (directory) return folders.get(key) ?? (open ? DefaultFolderOpened : DefaultFolder);
  const dot = key.lastIndexOf(".");
  return names.get(key) ?? (dot > 0 ? extensions.get(key.slice(dot + 1)) : undefined) ?? DefaultFile;
}

export function TreeIcon({ name, directory, open }: { name: string; directory?: boolean; open?: boolean }) {
  const icon = treeIcon(name, directory, open);
  return <svg aria-hidden="true" className="treeIcon" viewBox={`0 0 ${icon.width ?? 16} ${icon.height ?? 16}`}
    dangerouslySetInnerHTML={{ __html: icon.body }} />;
}
