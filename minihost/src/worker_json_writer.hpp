#pragma once

#include <cmath>
#include <cstdint>
#include <iomanip>
#include <locale>
#include <ostream>
#include <sstream>
#include <string>
#include <string_view>

namespace aexcompat::worker_json {

inline std::string escape_json_string(std::string_view input) {
  static constexpr char kHex[] = "0123456789abcdef";
  std::string output;
  output.reserve(input.size());
  for (unsigned char ch : input) {
    switch (ch) {
      case '"':
        output += "\\\"";
        break;
      case '\\':
        output += "\\\\";
        break;
      case '\b':
        output += "\\b";
        break;
      case '\f':
        output += "\\f";
        break;
      case '\n':
        output += "\\n";
        break;
      case '\r':
        output += "\\r";
        break;
      case '\t':
        output += "\\t";
        break;
      default:
        if (ch < 0x20) {
          output += "\\u00";
          output.push_back(kHex[(ch >> 4) & 0x0f]);
          output.push_back(kHex[ch & 0x0f]);
        } else {
          output.push_back(static_cast<char>(ch));
        }
        break;
    }
  }
  return output;
}

class JsonWriter {
 public:
  JsonWriter() : out_(owned_) { owned_.imbue(std::locale::classic()); }
  explicit JsonWriter(std::ostream& out, bool needs_comma = false)
      : out_(out), needs_comma_(needs_comma) {}

  JsonWriter(const JsonWriter&) = delete;
  JsonWriter& operator=(const JsonWriter&) = delete;

  JsonWriter& begin_object() {
    comma_if_needed();
    out_ << '{';
    needs_comma_ = false;
    return *this;
  }

  JsonWriter& end_object() {
    out_ << '}';
    needs_comma_ = true;
    return *this;
  }

  JsonWriter& begin_array() {
    comma_if_needed();
    out_ << '[';
    needs_comma_ = false;
    return *this;
  }

  JsonWriter& end_array() {
    out_ << ']';
    needs_comma_ = true;
    return *this;
  }

  JsonWriter& key(std::string_view name) {
    comma_if_needed();
    out_ << '"' << escape_json_string(name) << "\":";
    needs_comma_ = false;
    return *this;
  }

  JsonWriter& string_value(std::string_view value) {
    comma_if_needed();
    out_ << '"' << escape_json_string(value) << '"';
    needs_comma_ = true;
    return *this;
  }

  JsonWriter& preescaped_string_value(std::string_view value) {
    comma_if_needed();
    out_ << '"' << value << '"';
    needs_comma_ = true;
    return *this;
  }

  JsonWriter& int_value(int64_t value) {
    comma_if_needed();
    out_ << value;
    needs_comma_ = true;
    return *this;
  }

  JsonWriter& uint_value(uint64_t value) {
    comma_if_needed();
    out_ << value;
    needs_comma_ = true;
    return *this;
  }

  JsonWriter& double_value(double value) {
    comma_if_needed();
    if (!std::isfinite(value)) {
      out_ << "null";
    } else {
      out_ << value;
    }
    needs_comma_ = true;
    return *this;
  }

  JsonWriter& double_value(double value, int precision) {
    comma_if_needed();
    if (!std::isfinite(value)) {
      out_ << "null";
    } else {
      const auto saved = out_.precision();
      out_ << std::setprecision(precision) << value;
      out_.precision(saved);
    }
    needs_comma_ = true;
    return *this;
  }

  JsonWriter& bool_value(bool value) {
    comma_if_needed();
    out_ << (value ? "true" : "false");
    needs_comma_ = true;
    return *this;
  }

  JsonWriter& null_value() {
    comma_if_needed();
    out_ << "null";
    needs_comma_ = true;
    return *this;
  }

  JsonWriter& raw_value(std::string_view json) {
    comma_if_needed();
    out_ << json;
    needs_comma_ = true;
    return *this;
  }

  JsonWriter& raw_fragment(std::string_view json) {
    if (!json.empty()) {
      out_ << json;
      needs_comma_ = true;
    }
    return *this;
  }

  JsonWriter& field(std::string_view name, std::string_view value) {
    return key(name).string_value(value);
  }
  JsonWriter& field_preescaped(std::string_view name, std::string_view value) {
    return key(name).preescaped_string_value(value);
  }
  JsonWriter& field_int(std::string_view name, int64_t value) {
    return key(name).int_value(value);
  }
  JsonWriter& field_uint(std::string_view name, uint64_t value) {
    return key(name).uint_value(value);
  }
  JsonWriter& field_double(std::string_view name, double value) {
    return key(name).double_value(value);
  }
  JsonWriter& field_double(std::string_view name, double value, int precision) {
    return key(name).double_value(value, precision);
  }
  JsonWriter& field_bool(std::string_view name, bool value) {
    return key(name).bool_value(value);
  }
  JsonWriter& field_null(std::string_view name) {
    return key(name).null_value();
  }
  JsonWriter& field_raw(std::string_view name, std::string_view json) {
    return key(name).raw_value(json);
  }

  std::string str() const { return owned_.str(); }

 private:
  void comma_if_needed() {
    if (needs_comma_) out_ << ',';
  }

  std::ostringstream owned_;
  std::ostream& out_;
  bool needs_comma_{false};
};

}  // namespace aexcompat::worker_json
