# Word lists for the spell check

The program contains these lists, so checking needs no network and no installed
dictionary.

| File | Source | Licence |
| --- | --- | --- |
| `en.txt.gz` | [English Speller Database](https://github.com/en-wl/wordlist) (formerly SCOWL), commit `92f7c7b` | MIT-like, see `en-LICENSE.txt` |
| `de.txt.gz` | [German Wordlist](https://github.com/enz/german-wordlist), commit `1071d87` | CC0 1.0, see `de-LICENSE.txt` |
| `extra-*.txt` | Written for this project | Same as the project |

The usual German Hunspell dictionary is under the GPL and cannot be built into
the program. German compounds that are not in the list are accepted if their
parts are.

## Format

One word per line, sorted by its bytes. In the English list `<` marks American
and `>` British spellings, and `*` marks common words, which are suggested first.
In `extra-de.txt` a hyphen at the end marks the first part of a compound.

## Update

```sh
# in the English Speller Database
make
./scowl word-list 70 A 1 > lists/us.txt
./scowl word-list 70 B,Z 1 > lists/gb.txt
./scowl word-list 35 A 1 > lists/us35.txt
./scowl word-list 35 B,Z 1 > lists/gb35.txt
# here
python3 tools/make_dictionaries.py lists german-wordlist/words
```
