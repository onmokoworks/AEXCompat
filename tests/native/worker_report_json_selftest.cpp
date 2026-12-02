#include "worker_report.hpp"
#include "worker_json_writer.hpp"
#include "native_stdout_guard.hpp"

#include <cmath>
#include <cstdint>
#include <iostream>
#include <limits>
#include <sstream>
#include <streambuf>
#include <string>
#include <string_view>

namespace {

class ProtocolBuffer final : public std::streambuf {
 public:
  std::string bytes;
  int flushes{};

 protected:
  std::streamsize xsputn(const char* text, std::streamsize count) override {
    bytes.append(text, static_cast<std::size_t>(count));
    return count;
  }
  int overflow(int value) override {
    if (value != traits_type::eof()) bytes.push_back(static_cast<char>(value));
    return value;
  }
  int sync() override {
    ++flushes;
    return 0;
  }
};

class RejectingProtocolBuffer final : public std::streambuf {
 public:
  explicit RejectingProtocolBuffer(bool reject_flush)
      : reject_flush_(reject_flush) {}

 protected:
  std::streamsize xsputn(const char*, std::streamsize count) override {
    return reject_flush_ ? count : count - 1;
  }
  int sync() override { return reject_flush_ ? -1 : 0; }

 private:
  bool reject_flush_{};
};

// Minimal RFC 8259 structural + string-escape validator for selftest output.
class Rfc8259Validator {
 public:
  explicit Rfc8259Validator(std::string_view input) : text_(input) {}

  bool validate() {
    skip_ws();
    if (!parse_value()) return false;
    skip_ws();
    return pos_ == text_.size();
  }

 private:
  static bool is_hex(char c) {
    return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') ||
           (c >= 'A' && c <= 'F');
  }

  void skip_ws() {
    while (pos_ < text_.size() &&
           (text_[pos_] == ' ' || text_[pos_] == '\n' || text_[pos_] == '\r' ||
            text_[pos_] == '\t')) {
      ++pos_;
    }
  }

  bool parse_string() {
    if (pos_ >= text_.size() || text_[pos_++] != '"') return false;
    while (pos_ < text_.size()) {
      const unsigned char c = static_cast<unsigned char>(text_[pos_++]);
      if (c == '"') return true;
      if (c < 0x20) return false;  // Unescaped control character.
      if (c != '\\') continue;
      if (pos_ >= text_.size()) return false;
      const char esc = text_[pos_++];
      if (esc == '"' || esc == '\\' || esc == '/' || esc == 'b' || esc == 'f' ||
          esc == 'n' || esc == 'r' || esc == 't') {
        continue;
      }
      if (esc == 'u') {
        if (pos_ + 4 > text_.size()) return false;
        for (int i = 0; i < 4; ++i) {
          if (!is_hex(text_[pos_++])) return false;
        }
        continue;
      }
      return false;
    }
    return false;
  }

  bool parse_number() {
    if (pos_ < text_.size() && text_[pos_] == '-') ++pos_;
    if (pos_ >= text_.size() || text_[pos_] < '0' || text_[pos_] > '9') {
      return false;
    }
    if (text_[pos_] == '0') {
      ++pos_;
    } else {
      while (pos_ < text_.size() && text_[pos_] >= '0' && text_[pos_] <= '9') {
        ++pos_;
      }
    }
    if (pos_ < text_.size() && text_[pos_] == '.') {
      ++pos_;
      if (pos_ >= text_.size() || text_[pos_] < '0' || text_[pos_] > '9') {
        return false;
      }
      while (pos_ < text_.size() && text_[pos_] >= '0' && text_[pos_] <= '9') {
        ++pos_;
      }
    }
    if (pos_ < text_.size() && (text_[pos_] == 'e' || text_[pos_] == 'E')) {
      ++pos_;
      if (pos_ < text_.size() && (text_[pos_] == '+' || text_[pos_] == '-')) {
        ++pos_;
      }
      if (pos_ >= text_.size() || text_[pos_] < '0' || text_[pos_] > '9') {
        return false;
      }
      while (pos_ < text_.size() && text_[pos_] >= '0' && text_[pos_] <= '9') {
        ++pos_;
      }
    }
    return true;
  }

  bool parse_literal(std::string_view lit) {
    if (text_.substr(pos_, lit.size()) != lit) return false;
    pos_ += lit.size();
    return true;
  }

  bool parse_object() {
    ++pos_;  // '{'
    skip_ws();
    if (pos_ < text_.size() && text_[pos_] == '}') {
      ++pos_;
      return true;
    }
    for (;;) {
      skip_ws();
      if (!parse_string()) return false;
      skip_ws();
      if (pos_ >= text_.size() || text_[pos_++] != ':') return false;
      skip_ws();
      if (!parse_value()) return false;
      skip_ws();
      if (pos_ >= text_.size()) return false;
      const char next = text_[pos_++];
      if (next == '}') return true;
      if (next != ',') return false;
    }
  }

  bool parse_array() {
    ++pos_;  // '['
    skip_ws();
    if (pos_ < text_.size() && text_[pos_] == ']') {
      ++pos_;
      return true;
    }
    for (;;) {
      skip_ws();
      if (!parse_value()) return false;
      skip_ws();
      if (pos_ >= text_.size()) return false;
      const char next = text_[pos_++];
      if (next == ']') return true;
      if (next != ',') return false;
    }
  }

  bool parse_value() {
    if (pos_ >= text_.size()) return false;
    const char c = text_[pos_];
    if (c == '"') return parse_string();
    if (c == '{') return parse_object();
    if (c == '[') return parse_array();
    if (c == 't') return parse_literal("true");
    if (c == 'f') return parse_literal("false");
    if (c == 'n') return parse_literal("null");
    return parse_number();
  }

  std::string_view text_;
  std::size_t pos_{0};
};

bool run_json_writer_tests() {
  using aexcompat::worker_json::JsonWriter;
  using aexcompat::worker_json::escape_json_string;

  // Verify the validator itself rejects unescaped control characters.
  const std::string bad_control(std::string("{\"bad\":\"a") + '\x01' + "b\"}");
  if (Rfc8259Validator(bad_control).validate()) return false;

  // Escape policy: quotes, backslashes, \b \f \n \r \t, \x00 \x01 \x1f, UTF-8.
  const std::string control_input =
      std::string("q\"bs\\") + '\b' + '\f' + '\n' + '\r' + '\t' +
      std::string("\x00\x01\x1f", 3) + "end";
  const std::string escaped_controls = escape_json_string(control_input);
  if (escaped_controls != "q\\\"bs\\\\\\b\\f\\n\\r\\t\\u0000\\u0001\\u001fend") {
    return false;
  }

  // Printable ASCII preserved byte-for-byte; UTF-8 preserved byte-for-byte.
  const std::string utf8_input =
      "ASCII_!@#/~ \xe6\x97\xa5\xe6\x9c\xac\xe8\xaa\x9e \xf0\x9f\x8e\xac";
  if (escape_json_string(utf8_input) != utf8_input) return false;

  // Build a full structured JSON document with JsonWriter.
  JsonWriter writer;
  writer.begin_object()
      .field("escaped", control_input)
      .field("utf8", utf8_input)
      .field_int("signed", -42)
      .field_uint("unsigned", uint64_t{18446744073709551615ULL})
      .field_bool("ok", true)
      .field_bool("fail", false)
      .field_null("empty")
      .field_double("ratio", 0.5)
      .field_raw("raw", "{\"nested\":1}")
      .key("items")
      .begin_array()
      .int_value(1)
      .string_value("a\"b\\c")
      .null_value()
      .end_array()
      .end_object();
  const std::string doc = writer.str();
  if (!Rfc8259Validator(doc).validate()) return false;

  const std::string expected =
      "{\"escaped\":\"q\\\"bs\\\\\\b\\f\\n\\r\\t\\u0000\\u0001\\u001fend\","
      "\"utf8\":\"" + utf8_input + "\","
      "\"signed\":-42,"
      "\"unsigned\":18446744073709551615,"
      "\"ok\":true,"
      "\"fail\":false,"
      "\"empty\":null,"
      "\"ratio\":0.5,"
      "\"raw\":{\"nested\":1},"
      "\"items\":[1,\"a\\\"b\\\\c\",null]}";
  if (doc != expected) return false;

  // Verify external-stream append mode (used by worker_render_report.cpp),
  // non-finite doubles -> null, precision overload, field_preescaped, and empty raw_fragment.
  std::ostringstream streamed;
  streamed << "{\"head\":1";
  JsonWriter appender(streamed, /*needs_comma=*/true);
  appender.field("msg", "line1\nline2")
      .raw_fragment("")
      .raw_fragment(",\"extra\":true")
      .field_preescaped("pre", "already\\\"escaped")
      .field_double("nan_v", std::numeric_limits<double>::quiet_NaN())
      .field_double("inf_v", std::numeric_limits<double>::infinity())
      .field_double("ninf_v", -std::numeric_limits<double>::infinity())
      .field_double("prec_nan", std::numeric_limits<double>::quiet_NaN(), 17)
      .field_double("prec_val", 0.125, 17)
      .field_int("tail", 2)
      .end_object();
  const std::string streamed_doc = streamed.str();
  if (streamed_doc !=
      "{\"head\":1,\"msg\":\"line1\\nline2\",\"extra\":true,"
      "\"pre\":\"already\\\"escaped\","
      "\"nan_v\":null,\"inf_v\":null,\"ninf_v\":null,"
      "\"prec_nan\":null,\"prec_val\":0.125,\"tail\":2}") {
    return false;
  }
  return Rfc8259Validator(streamed_doc).validate();
}

}  // namespace

#ifdef AEXCOMPAT_SELFTEST_ENTRY
int AEXCOMPAT_SELFTEST_ENTRY()
#else
int main()
#endif
{
  aexcompat::worker_report::L2ReportContext report;
  report.status = "parameters_inspected";
  aexcompat::worker_report::ParameterSnapshot parameter;
  parameter.index = 1;
  parameter.has_numeric = true;
  parameter.valid_min = 0.0;
  parameter.valid_max = std::numeric_limits<double>::infinity();
  parameter.slider_min = -std::numeric_limits<double>::infinity();
  parameter.slider_max = 100.0;
  parameter.default_value = std::numeric_limits<double>::quiet_NaN();
  parameter.has_current = true;
  parameter.current_value = 25.0;
  parameter.component_count = 3;
  parameter.default_components = {0.0, std::numeric_limits<double>::infinity(), 1.0};
  parameter.current_components = {0.0, 0.5, std::numeric_limits<double>::quiet_NaN()};
  report.parameters.push_back(parameter);

  const std::string json = aexcompat::worker_report::serialize_l2_report(report);
  ProtocolBuffer protocol_buffer;
  std::streambuf* original = std::cout.rdbuf(&protocol_buffer);
  const std::string protocol_document =
      "{\"stage\":\"discovery_session\",\"payload\":\"" +
      std::string(16 * 1024, 'x') + "\"}\n";
  const bool protocol_written =
      aexcompat::worker_runtime::emit_protocol_stdout(protocol_document);
  std::cout.rdbuf(original);

  RejectingProtocolBuffer short_write(false);
  std::cout.rdbuf(&short_write);
  const bool short_write_rejected =
      !aexcompat::worker_runtime::emit_protocol_stdout(protocol_document);
  std::cout.rdbuf(original);
  std::cout.clear();

  RejectingProtocolBuffer failed_flush(true);
  std::cout.rdbuf(&failed_flush);
  const bool failed_flush_rejected =
      !aexcompat::worker_runtime::emit_protocol_stdout(protocol_document);
  std::cout.rdbuf(original);
  std::cout.clear();

  const bool json_writer_ok = run_json_writer_tests();
  const bool passed =
      json_writer_ok &&
      json.find("\"valid_max\":null") != std::string::npos &&
      json.find("\"slider_min\":null") != std::string::npos &&
      json.find("\"default\":null") != std::string::npos &&
      json.find("\"default_components\":[0,null,1]") != std::string::npos &&
      json.find("\"current_components\":[0,0.5,null]") != std::string::npos &&
      json.find(":inf") == std::string::npos &&
      json.find(":-inf") == std::string::npos &&
      json.find(":nan") == std::string::npos &&
      protocol_written &&
      protocol_buffer.bytes == protocol_document &&
      protocol_buffer.flushes == 1 && short_write_rejected &&
      failed_flush_rejected;
  std::cout << "{\"worker_report_json\":\""
            << (passed ? "passed" : "failed")
            << "\",\"json_writer_ok\":" << (json_writer_ok ? "true" : "false")
            << ",\"nonfinite_values\":\"null\",\"protocol_bytes\":"
            << protocol_buffer.bytes.size()
            << ",\"protocol_flushes\":" << protocol_buffer.flushes
            << ",\"protocol_fail_closed\":"
            << (short_write_rejected && failed_flush_rejected ? "true" : "false")
            << "}\n";
  return passed ? 0 : 1;
}
