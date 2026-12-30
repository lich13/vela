import Foundation

// What Swift says itself, in the language shown. It is written in Simplified
// Chinese, which is its key in the dictionaries of `i18n.rs`: how a text is
// looked up and filled in is Rust's alone.

/// The text shown for a key and the JSON array of its values; none where it is
/// shown as it is written.
typealias WordsCallback = @convention(c) (
    UnsafePointer<CChar>?, UnsafePointer<CChar>?
) -> UnsafePointer<CChar>?
var askWords: WordsCallback?

/// A text and, in it, the values: `{0}` in the key is where the first stands.
struct Sentence: ExpressibleByStringInterpolation {
    struct StringInterpolation: StringInterpolationProtocol {
        fileprivate var written = ""
        fileprivate var key = ""
        fileprivate var values: [String] = []

        init(literalCapacity: Int, interpolationCount: Int) {}
        mutating func appendLiteral(_ literal: String) {
            written += literal
            key += literal
        }
        mutating func appendInterpolation<Value>(_ value: Value) {
            let value = String(describing: value)
            written += value
            key += "{\(values.count)}"
            values.append(value)
        }
    }

    fileprivate let parts: StringInterpolation

    init(stringLiteral value: String) {
        var parts = StringInterpolation(literalCapacity: 0, interpolationCount: 0)
        parts.appendLiteral(value)
        self.parts = parts
    }
    init(stringInterpolation: StringInterpolation) { parts = stringInterpolation }
}

/// `sentence` in the language shown.
func t(_ sentence: Sentence) -> String {
    let parts = sentence.parts
    guard let values = try? JSONEncoder().encode(parts.values),
        let told = askWords?(parts.key, String(decoding: values, as: UTF8.self))
    else { return parts.written }
    return String(cString: told)
}
