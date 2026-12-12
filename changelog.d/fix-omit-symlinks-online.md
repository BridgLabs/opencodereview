### Fixed

- Review pull requests that add or change a symlink or a submodule next to other files. Before, the
  review failed with "Evidence path is excluded by policy: NonRegular"; now the link is left out
  like a binary file and the other files are reviewed.
